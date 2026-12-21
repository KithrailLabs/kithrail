use anyhow::Result;
use kithrail_core::*;
use kithrail_identity::Identity;
use kithrail_store::Store;
use kithrail_sync::Peer;
use tempfile::tempdir;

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
    timeout(Duration::from_secs(2), pb.notified()).await?;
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
