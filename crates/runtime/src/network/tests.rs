use super::*;
use kithrail_identity::Identity;
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn interrupted_pull_releases_slot_and_keeps_one_current_address_in_order() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Store::open(root.path().join("node"), Identity::generate())?;
    let peer = Peer::loopback(store, 0).await?;
    let mut queue = PullQueue::default();
    let stale = peer.address("project");
    let other = peer.address("other");
    let mut fresh = stale.clone();
    fresh.addr = fresh.addr.with_ip_addr("127.0.0.1:1".parse()?);
    queue.schedule(stale.clone());
    queue.schedule(fresh.clone());
    let (key, first) = queue.next().unwrap();
    assert_eq!(first.addr, fresh.addr);
    let mut tasks = JoinSet::new();
    let task = tasks.spawn(std::future::pending::<()>());
    queue.running.insert(task.id(), key);
    for _ in 0..100 {
        queue.schedule(stale.clone());
    }
    queue.schedule(other);
    queue.schedule(fresh.clone());
    assert_eq!(queue.ready.len(), 1);
    assert_eq!(queue.pending.len(), 2);
    task.abort();
    let error = tasks.join_next_with_id().await.unwrap().unwrap_err();
    assert!(error.is_cancelled());
    queue.finished(error.id());
    assert_eq!(queue.next().unwrap().1.project, "other");
    let (_, last) = queue.next().unwrap();
    assert_eq!(last.project, "project");
    assert_eq!(last.addr, fresh.addr);
    assert!(queue.running.is_empty() && queue.pending.is_empty() && queue.next().is_none());
    peer.close().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn periodic_sync_recovers_signed_records_and_artifacts_without_gossip() -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("contributor");
    std::fs::create_dir(&home)?;
    let owner = Store::open(root.path().join("owner"), Identity::generate())?;
    let client = Store::open(home.join("data"), Identity::generate())?;
    let project = owner.create(ProjectSpec::observe("Workshop", "Test quiet sync"))?;
    let grant = Grant {
        device: client.identity().device(),
        role: Role::Contributor,
        trusted: false,
        expires: 0,
    };
    let invitation = owner.invite(&project, grant, 600)?;
    client.join(&owner.identity().id(), &invitation)?;
    let source = Peer::loopback(owner.clone(), 0).await?;
    let receiver = Peer::loopback(client.clone(), 0).await?;
    receiver.pair(&source.address(&project))?;
    let rt = Runtime::new(client.clone(), home, Some(receiver))?;
    let peer = rt.peer.as_deref().unwrap();
    // Neither peer joins a topic. The owner only serves pulls and never
    // connects to the receiver. Append after the initial pull has settled.
    let check = async {
        while !rt.state.lock().links.values().any(|link| link.online) {
            sleep(Duration::from_millis(10)).await;
        }
        sleep(Duration::from_millis(450)).await;
        let payload = b"offline evidence";
        let object = owner.put(&project, payload)?;
        owner.append(
            &project,
            Action::Knowledge {
                note: Note {
                    title: "Travel".into(),
                    text: "Use the empty siding".into(),
                    evidence: vec![object.clone()],
                    links: vec![],
                    alternatives: vec![],
                },
            },
        )?;
        while client.get(&project, &object).is_err() {
            sleep(Duration::from_millis(15)).await;
        }
        assert_eq!(client.get(&project, &object)?, payload);
        assert_eq!(
            digest(&client.view(&project)?),
            digest(&owner.view(&project)?)
        );
        // Revocation is delivered by the durable protocol too. It must end
        // scheduling even without an active subscription.
        owner.revoke(&project, &client.identity().id())?;
        while client.charter(&project)?.head() != owner.charter(&project)?.head() {
            sleep(Duration::from_millis(15)).await;
        }
        assert!(peer.contacts(&project).is_err());
        Ok::<(), anyhow::Error>(())
    };
    tokio::select! {
        _ = rt.reconcile(peer, Duration::from_millis(120)) => panic!("sync exited"),
        result = timeout(Duration::from_secs(8), check) => result??,
    }
    peer.close().await?;
    source.close().await?;
    Ok(())
}

#[tokio::test]
async fn overlapping_pulls_clear_status_on_cancellation_without_claiming_success() -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("node");
    std::fs::create_dir(&home)?;
    let store = Store::open(home.join("data"), Identity::generate())?;
    let peer = Peer::loopback(store.clone(), 0).await?;
    let address = peer.address("fixture");
    let rt = Runtime::new(store, home, Some(peer))?;
    let a = PullGuard::start(&rt.state, &address);
    let b = PullGuard::start(&rt.state, &address);
    let link = || rt.state.lock().links.values().next().unwrap().clone();
    let started = link().pulling_since.unwrap();
    assert_eq!(link().active_pulls, 2);
    drop(a);
    assert_eq!(link().pulling_since, Some(started));
    drop(b);
    let done = link();
    assert!(!done.online && done.last_sync == 0);
    assert!(done.last_pull_ms.is_none() && done.pulling_since.is_none());
    assert!(serde_json::to_value(done)?.get("active_pulls").is_none());
    rt.peer.as_ref().unwrap().close().await?;
    Ok(())
}

#[tokio::test]
async fn backlogged_projects_share_a_destination_and_leave_other_peers_available() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut tasks = JoinSet::new();
    let mut queue = PullQueue::default();
    let first = Peer::loopback(
        Store::open(root.path().join("one"), Identity::generate())?,
        0,
    )
    .await?;
    let second = Peer::loopback(
        Store::open(root.path().join("two"), Identity::generate())?,
        0,
    )
    .await?;
    for i in 0..64 {
        queue.schedule(first.address(&i.to_string()));
    }
    queue.schedule(second.address("other"));
    for _ in 0..PER_DEVICE {
        let (key, address) = queue.next().unwrap();
        assert_eq!(address.addr.id, first.address("0").addr.id);
        let task = tasks.spawn(std::future::pending::<()>());
        queue.running.insert(task.id(), key);
    }
    assert_eq!(queue.next().unwrap().1.project, "other");
    assert!(queue.next().is_none());
    tasks.abort_all();
    while let Some(result) = tasks.join_next_with_id().await {
        queue.finished(result.unwrap_err().id());
    }
    for i in PER_DEVICE..64 {
        assert_eq!(queue.next().unwrap().1.project, i.to_string());
    }
    assert!(queue.next().is_none());
    first.close().await?;
    second.close().await?;
    Ok(())
}
