use anyhow::Result;
use kithrail_core::*;
use kithrail_identity::Identity;
use kithrail_store::Store;
use kithrail_sync::Peer;
use tempfile::tempdir;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn either_peer_can_defer_artifacts_without_losing_their_references() -> Result<()> {
    let tmp = tempdir()?;
    let a = Store::open(tmp.path().join("author"), Identity::generate())?;
    let b = Store::open(tmp.path().join("reader"), Identity::generate())?;
    let p = a.create(ProjectSpec::observe("Offline", "Resumable artifacts"))?;
    let ticket = a.invite(
        &p,
        Grant {
            device: b.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    b.join(&a.identity().id(), &ticket)?;
    // A packet that fills the entire minute leaves no room for the request
    // and inventory. This is the exact boundary shown in Device budgets.
    const PACKET: usize = 2 * 1024 * 1024;
    let payload = vec![7; PACKET - 48];
    let id = a.put(&p, &payload)?;
    assert_eq!(a.packet(&p, &id)?.len(), PACKET);
    a.append(
        &p,
        Action::Knowledge {
            note: Note {
                title: "Evidence".into(),
                text: "Attached".into(),
                evidence: vec![id.clone()],
                alternatives: vec![],
                links: vec![],
            },
        },
    )?;
    let server = Peer::loopback(a.clone(), 0).await?;
    let client = Peer::loopback(b.clone(), 0).await?;
    let remote = server.address(&p);
    let limit = |db: &Store, mib| -> Result<()> {
        let status = db.physical_limits()?;
        db.configure_physical_limits(
            status["expected"].as_str().unwrap(),
            kithrail_store::PhysicalLimits {
                power: None,
                peer_mib_per_minute: Some(mib),
            },
        )?;
        Ok(())
    };
    limit(&b, 1)?;
    let first = client.pull(&remote).await?;
    assert!(first.events > 0);
    assert_eq!(first.deferred, 1);
    assert_eq!(first.largest_deferred, PACKET as u64);
    assert!(b.get(&p, &id).is_err());
    assert_eq!(digest(&a.view(&p)?), digest(&b.view(&p)?));
    limit(&b, 2)?;
    let at_limit = client.pull(&remote).await?;
    assert_eq!(at_limit.deferred, 1);
    assert_eq!(at_limit.largest_deferred, PACKET as u64);
    assert_eq!(at_limit.objects, 0);
    assert!(b.get(&p, &id).is_err());
    limit(&b, 4)?;
    limit(&a, 1)?;
    assert_eq!(client.pull(&remote).await?.deferred, 1);
    assert!(b.get(&p, &id).is_err());
    limit(&b, 8)?;
    limit(&a, 2)?;
    let remote_held = client.pull(&remote).await?;
    assert_eq!(remote_held.deferred, 1);
    assert_eq!(remote_held.largest_deferred, PACKET as u64);
    assert!(b.get(&p, &id).is_err());
    limit(&a, 8)?;
    assert_eq!(client.pull(&remote).await?.objects, 1);
    assert_eq!(b.get(&p, &id)?, payload);
    for node in [&a, &b] {
        assert!(node.physical_limits()?["payload_bytes"].as_u64().unwrap() > payload.len() as u64);
    }
    client.close().await?;
    server.close().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn quic_partition_object_and_restart() -> Result<()> {
    let dir = tempdir()?;
    let open = |n: &str| Store::open(dir.path().join(n), Identity::generate());
    let a = open("owner")?;
    let b = open("engineer")?;
    let c = open("artist")?;
    let p = a.create(ProjectSpec::observe("Pilot", "One shared world"))?;
    let private = a.create(ProjectSpec::observe("Unrelated", "Never share"))?;
    for db in [&b, &c] {
        let grant = Grant {
            device: db.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        };
        let ticket = a.invite(&p, grant, 600)?;
        db.join(&a.identity().id(), &ticket)?;
    }
    let pa = Peer::bind(a.clone(), 0, None).await?;
    let pb = Peer::bind(b.clone(), 0, None).await?;
    let pc = Peer::bind(c.clone(), 0, None).await?;
    let owner = pa.address(&p);
    assert!(pb.pull(&pa.address(&private)).await.is_err());
    pb.pull(&owner).await?;
    pc.pull(&owner).await?;
    let learned = pc
        .contacts(&p)?
        .into_iter()
        .find(|a| a.addr.id == pb.addr().id)
        .expect("other contributor learned from a single introduction");
    pc.pull(&learned).await?;
    assert!(pb.contacts(&p)?.iter().any(|a| a.addr.id == pc.addr().id));
    assert_eq!(b.projects()?.len(), 1);
    let payload = vec![7u8; 2 * 1024 * 1024];
    let obj = b.put(&p, &payload)?;
    let small = b.put(&p, b"small note")?;
    b.append(
        &p,
        Action::Knowledge {
            note: Note {
                title: "Studio".into(),
                text: "Preview only".into(),
                evidence: vec![obj.clone(), small.clone()],
                alternatives: vec![],
                links: vec![],
            },
        },
    )?;
    c.append(
        &p,
        Action::Message {
            channel: Channel::Project,
            agent: None,
            text: "Work continued while offline".into(),
        },
    )?;
    let limited = pa.pull_limited(&pb.address(&p), 1024).await?;
    assert!(limited.events > 0);
    assert_eq!(
        (limited.objects, limited.bytes, limited.deferred),
        (1, 58, 1)
    );
    assert_eq!(limited.deferred_bytes, payload.len() as u64 + 48);
    assert_eq!(a.get(&p, &small)?, b"small note");
    assert!(a.get(&p, &obj).is_err());
    // One large packet remains. Shrink a live per-pull allowance during
    // inventory, before the body and while the body is arriving. Raising
    // the limit cannot widen a pull that started with no authority.
    for stop_at in 0..=3 {
        let readings = std::cell::Cell::new(0);
        let blocked = pa
            .pull_controlled(&pb.address(&p), || {
                let sample = readings.get();
                readings.set(sample + 1);
                if sample == stop_at {
                    0
                } else {
                    4 * 1024 * 1024
                }
            })
            .await?;
        assert_eq!((blocked.objects, blocked.deferred), (0, 1));
        assert_eq!(
            blocked.bytes,
            if stop_at == 3 {
                payload.len() as u64 + 48
            } else {
                0
            }
        );
        assert!(a.get(&p, &obj).is_err());
    }
    let restored = pa.pull(&pb.address(&p)).await?;
    assert_eq!(restored.objects, 1);
    assert_eq!(a.get(&p, &obj)?, payload);
    pa.pull(&pc.address(&p)).await?;
    pb.pull(&owner).await?;
    pc.pull(&owner).await?;
    let unchanged = pc.pull(&owner).await?;
    assert!(!unchanged.changed);
    assert_eq!((unchanged.event_pages, unchanged.object_pages), (0, 0));
    assert_eq!(digest(&a.view(&p)?), digest(&c.view(&p)?));
    assert_eq!(digest(&b.view(&p)?), digest(&c.view(&p)?));
    assert_eq!(c.get(&p, &obj)?, payload);
    pb.close().await?;
    drop(pb);
    let pb = Peer::bind(b.clone(), 0, None).await?;
    pb.pull(&owner).await?;
    pa.subscribe(&p).await?;
    pb.subscribe(&p).await?;
    pc.subscribe(&p).await?;
    pa.announce(&p, "hint").await?;
    a.revoke(&p, &c.identity().id())?;
    let removal = a.charter(&p)?.head();
    assert!(pa.announce(&p, "old topic").await.is_err());
    pa.subscribe(&p).await?;
    pa.announce(&p, "fresh topic").await?;
    let later = Identity::generate();
    a.invite(
        &p,
        Grant {
            device: later.device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    assert!(pc.pull(&owner).await.is_err());
    let notice = c.charter(&p)?;
    assert_eq!(notice.head(), removal);
    assert!(pc.contacts(&p).is_err());
    assert!(pc.announce(&p, "after revocation").await.is_err());
    assert!(pc.subscribe(&p).await.is_err());
    assert!(notice.envelopes.is_empty());
    assert!(!notice.current().grants.contains_key(&later.id()));
    c.rebuild(&p)?;
    pb.pull(&owner).await?;
    assert!(b.charter(&p)?.current().grants.contains_key(&later.id()));
    assert!(
        !c.charter(&p)?
            .current()
            .grants
            .contains_key(&c.identity().id())
    );
    pa.close().await?;
    pb.close().await?;
    pc.close().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn only_changed_inventory_pages_are_requested() -> Result<()> {
    let dir = tempdir()?;
    let db = Store::open(dir.path().join("a"), Identity::generate())?;
    let other = Store::open(dir.path().join("b"), Identity::generate())?;
    let p = db.create(ProjectSpec::observe(
        "Inventory",
        "Synchronize incrementally",
    ))?;
    let grant = Grant {
        device: other.identity().device(),
        role: Role::Contributor,
        trusted: false,
        expires: 0,
    };
    let ticket = db.invite(&p, grant, 600)?;
    other.join(&db.identity().id(), &ticket)?;
    let a = Peer::bind(db.clone(), 0, None).await?;
    let b = Peer::bind(other.clone(), 0, None).await?;
    for i in 0..260 {
        db.append(
            &p,
            Action::Message {
                channel: Channel::Project,
                agent: None,
                text: format!("Record {i}"),
            },
        )?;
    }
    let addr = a.address(&p);
    let first = b.pull(&addr).await?;
    assert_eq!(first.event_pages, 2);
    assert_eq!(first.events, 261);
    let none = b.pull(&addr).await?;
    assert_eq!((none.event_pages, none.events), (0, 0));
    db.append(
        &p,
        Action::Message {
            channel: Channel::Project,
            agent: None,
            text: "New record".to_string(),
        },
    )?;
    let last = b.pull(&addr).await?;
    assert_eq!((last.event_pages, last.events), (1, 1));
    assert_eq!(digest(&db.view(&p)?), digest(&other.view(&p)?));
    a.close().await?;
    b.close().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn owner_leaving_the_old_topic_prompts_a_membership_check() -> Result<()> {
    use tokio::time::{Duration, timeout};
    let dir = tempdir()?;
    let owner = Store::open(dir.path().join("owner"), Identity::generate())?;
    let member = Store::open(dir.path().join("member"), Identity::generate())?;
    let project = owner.create(ProjectSpec::observe(
        "Membership",
        "Notice policy rotations",
    ))?;
    let invitation = owner.invite(
        &project,
        Grant {
            device: member.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    member.join(&owner.identity().id(), &invitation)?;
    let publisher = Peer::loopback(owner.clone(), 0).await?;
    let recipient = Peer::loopback(member.clone(), 0).await?;
    recipient.pull(&publisher.address(&project)).await?;
    let changed = || timeout(Duration::from_secs(4), recipient.notified_contacts());
    // Drain the initial pairing, then observe the live topic connection.
    assert_eq!(changed().await?.len(), 1);
    publisher.subscribe(&project).await?;
    recipient.subscribe(&project).await?;
    assert_eq!(changed().await?.len(), 1);
    owner.revoke(&project, &member.identity().id())?;
    publisher.subscribe(&project).await?;
    assert!(publisher.contacts(&project)?.is_empty());
    let checks = changed().await?;
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].addr.id, publisher.addr().id);
    // A dropped connection is only a hint. Require a signed removal.
    assert!(
        member
            .charter(&project)?
            .current()
            .grants
            .contains_key(&member.identity().id())
    );
    assert!(recipient.pull(&checks[0]).await.is_err());
    assert!(
        !member
            .charter(&project)?
            .current()
            .grants
            .contains_key(&member.identity().id())
    );
    recipient.close().await?;
    publisher.close().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn notifications_query_only_the_current_sending_member() -> Result<()> {
    use std::time::Duration;
    use tokio::time::timeout;
    let dir = tempdir()?;
    let open = |name| Store::open(dir.path().join(name), Identity::generate());
    let owner = open("owner")?;
    let author = open("author")?;
    let other = open("other")?;
    let project = owner.create(ProjectSpec::observe("Workshop", "Sync decisions"))?;
    for db in [&other, &author] {
        let invite = owner.invite(
            &project,
            Grant {
                device: db.identity().device(),
                role: Role::Contributor,
                trusted: false,
                expires: 0,
            },
            600,
        )?;
        db.join(&owner.identity().id(), &invite)?;
    }
    let recipient = Peer::loopback(owner.clone(), 0).await?;
    let writer = Peer::loopback(author.clone(), 0).await?;
    let idle = Peer::loopback(other, 0).await?;
    recipient.pair(&idle.address(&project))?;
    writer.pull(&recipient.address(&project)).await?;
    assert_eq!(recipient.contacts(&project)?.len(), 2);
    let changes = || timeout(Duration::from_secs(2), recipient.notified_contacts());
    assert_eq!(changes().await?.len(), 2);
    for i in 0..2 {
        author.append(
            &project,
            Action::Message {
                channel: Channel::Project,
                agent: None,
                text: format!("Update {i}"),
            },
        )?;
        writer.pull(&recipient.address(&project)).await?;
        if i == 0 {
            let selected = changes().await?;
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].addr.id, writer.addr().id);
            recipient.pull(&selected[0]).await?;
            assert_eq!(
                digest(&author.view(&project)?),
                digest(&owner.view(&project)?)
            );
        } else {
            // The hint was legitimate on receipt. Revocation precedes
            // scheduling, so even a queued address must disappear.
            owner.revoke(&project, &author.identity().id())?;
            assert!(changes().await?.is_empty());
            assert_eq!(recipient.contacts(&project)?.len(), 1);
        }
    }
    recipient.close().await?;
    writer.close().await?;
    idle.close().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn authenticated_pull_wakes_a_stale_peer_even_without_gossip() -> Result<()> {
    use std::time::Duration;
    use tokio::time::timeout;
    let dir = tempdir()?;
    let a = Store::open(dir.path().join("owner"), Identity::generate())?;
    let b = Store::open(dir.path().join("engineer"), Identity::generate())?;
    let p = a.create(ProjectSpec::observe("Workshop", "Update all members"))?;
    let invitation = a.invite(
        &p,
        Grant {
            device: b.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    b.join(&a.identity().id(), &invitation)?;
    let pa = Peer::bind(a.clone(), 0, None).await?;
    let pb = Peer::bind(b.clone(), 0, None).await?;
    // Establish contact cards and drain discovery notifications.
    pb.pull(&pa.address(&p)).await?;
    pa.pull(&pb.address(&p)).await?;
    timeout(Duration::from_secs(2), pa.notified()).await?;
    timeout(Duration::from_secs(2), pb.notified()).await?;
    let write = |store: &Store, text: &str| {
        store.append(
            &p,
            Action::Message {
                channel: Channel::Project,
                agent: None,
                text: text.into(),
            },
        )
    };
    write(&a, "Mine")?;
    write(&b, "Yours")?;
    // Identical event counts, different events. Only A initiates a pull.
    assert_eq!(pa.pull(&pb.address(&p)).await?.events, 1);
    let contacts = timeout(Duration::from_secs(2), pb.notified_contacts()).await?;
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].addr.id, pa.address(&p).addr.id);
    assert_eq!(contacts[0].project, p);
    assert_eq!(pb.pull(&pa.address(&p)).await?.events, 1);
    assert_eq!(digest(&a.view(&p)?), digest(&b.view(&p)?));
    // Equal histories must not create a ping-pong loop.
    pa.pull(&pb.address(&p)).await?;
    assert!(
        timeout(Duration::from_millis(120), pa.notified())
            .await
            .is_err()
    );
    assert!(
        timeout(Duration::from_millis(120), pb.notified())
            .await
            .is_err()
    );
    write(&a, "New decision")?;
    assert!(!pa.pull(&pb.address(&p)).await?.changed);
    timeout(Duration::from_secs(2), pb.notified()).await?;
    assert_eq!(pb.pull(&pa.address(&p)).await?.events, 1);
    pa.close().await?;
    pb.close().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rehearsal_is_bound_to_loopback_and_rejects_nonlocal_cards() -> Result<()> {
    let home = tempdir()?;
    let db = Store::open(home.path().join("local"), Identity::generate())?;
    let peer = Peer::loopback(db.clone(), 0).await?;
    assert!(peer.loopback_only() && peer.custom_network());
    let good = peer.address("test");
    peer.check_contact(&good)?;
    let endpoints: Vec<_> = good.addr.ip_addrs().copied().collect();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].ip(), std::net::Ipv4Addr::LOCALHOST);
    let mut injected = good.clone();
    injected.addr = injected.addr.with_ip_addr("192.0.2.1:9000".parse()?);
    assert!(peer.check_contact(&injected).is_err());
    let mut empty = good.clone();
    empty.addr.addrs.clear();
    assert!(peer.check_contact(&empty).is_err());
    assert!(db.local::<(u16, u16)>("network/udp-ports")?.is_none());
    peer.close().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_delivery_and_custody_survive_disconnect_and_encrypted_recovery() -> Result<()> {
    use kithrail_sync::{confirmations, last_integrity, verify_holdings};
    let root = tempdir()?;
    let who = Identity::generate();
    let a = Store::open(root.path().join("owner"), who.clone())?;
    let b = Store::open(root.path().join("worker"), Identity::generate())?;
    let c = Store::open(root.path().join("offline"), Identity::generate())?;
    let p = a.create(ProjectSpec::observe("Search", "Preserve equal-score order"))?;
    for db in [&b, &c] {
        let invitation = a.invite(
            &p,
            Grant {
                device: db.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            600,
        )?;
        db.join(&a.identity().id(), &invitation)?;
    }
    let author = a.identity().id();
    let worker = b.identity().id();
    let offline = c.identity().id();
    let owner = Peer::loopback(a.clone(), 0).await?;
    let peer = Peer::loopback(b.clone(), 0).await?;
    let absent = Peer::loopback(c.clone(), 0).await?;
    let pull = || owner.address(&p);
    let status = || confirmations(&a, &a.view(&p)?);
    peer.pull(&pull()).await?;
    absent.pull(&pull()).await?;
    owner.pull(&peer.address(&p)).await?;
    owner.pull(&absent.address(&p)).await?;
    assert!(!status()?[&worker].current_control);
    let payload =
        b"Query: station. Results 41 and 27 have equal scores. Their input order must be retained.";
    let key = a.put(&p, payload)?;
    a.append(
        &p,
        Action::Knowledge {
            note: Note {
                title: "Stable sorting".into(),
                text: "Use input order to break ties.".into(),
                evidence: vec![key.clone()],
                alternatives: vec!["Order by numeric ID".into()],
                links: vec![],
            },
        },
    )?;
    a.append(&p, Action::Pause { paused: true })?;
    let limit = peer.pull_limited(&pull(), 0).await?;
    assert_eq!(limit.deferred, 1);
    assert!(b.view(&p)?.paused);
    // Online or having sent the events does not prove peer receipt.
    assert!(!status()?[&worker].current_control);
    owner.pull(&peer.address(&p)).await?;
    let received = status()?;
    assert!(received[&worker].current_control);
    assert!(!received[&worker].matching_inventory && !received[&offline].current_control);
    assert!(verify_holdings(&b, &p, || false).is_err());
    peer.pull(&pull()).await?;
    assert!(verify_holdings(&b, &p, || true).is_err());
    let proof = verify_holdings(&b, &p, || false)?;
    assert_eq!(proof.files, 1);
    owner.pull(&peer.address(&p)).await?;
    let received = status()?;
    assert!(received[&worker].matching_inventory);
    assert_eq!(received[&worker].checked, Some(proof.checked));
    assert!(verify_holdings(&a, &p, || false).is_ok());
    assert!(last_integrity(&a, &a.view(&p)?).is_some());
    let copy = root.path().join("encrypted.backup");
    a.backup(&copy)?;
    assert!(
        !std::fs::read(&copy)?
            .windows(payload.len())
            .any(|buf| buf == payload)
    );
    let restored = Store::open(&copy, who)?;
    assert_eq!(restored.get(&p, &key)?, payload);
    assert_eq!(restored.identity().id(), author);
    assert!(confirmations(&restored, &restored.view(&p)?)?[&worker].current_control);
    assert!(verify_holdings(&restored, &p, || false).is_ok());
    for action in [
        Action::Pause { paused: true },
        Action::OrganizationPause { paused: true },
        Action::Pause { paused: false },
        Action::OrganizationPause { paused: false },
    ] {
        a.append(&p, action)?;
        assert!(!status()?[&worker].current_control);
        peer.pull(&pull()).await?;
        owner.pull(&peer.address(&p)).await?;
        assert!(status()?[&worker].current_control);
        assert!(!status()?[&offline].current_control);
    }
    assert!(!b.view(&p)?.paused);
    let state = digest(&a.view(&p)?);
    a.rebuild(&p)?;
    assert_eq!(state, digest(&a.view(&p)?));
    a.revoke(&p, &worker)?;
    assert!(!status()?.contains_key(&worker));
    assert!(last_integrity(&a, &a.view(&p)?).is_none());
    owner.close().await?;
    peer.close().await?;
    absent.close().await?;
    Ok(())
}
