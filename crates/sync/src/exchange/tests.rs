//! Interrupt replies over actual loopback QUIC connections. The remote
//! endpoint serves the normal protocol on the replacement connection.
use super::*;
use kithrail_core::{Action, Grant, Note, ProjectSpec, Role};
use kithrail_identity::Identity;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::time::sleep;

const GAP: Duration = Duration::from_millis(250);

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Fault {
    Busy,
    BusyTwice,
    Index,
    Page,
    Records,
    Wake,
    Refresh,
    RefreshTwice,
    RefreshBlob,
    Deny,
    Revoke,
    Trickle,
    Twice,
    Blob,
}

#[derive(Debug, Clone)]
struct Interrupted {
    server: Server,
    connections: Arc<AtomicUsize>,
    fault: Fault,
    stalled: Arc<Notify>,
}

impl Interrupted {
    async fn respond(&self, conn: Connection) -> Result<()> {
        let db = &self.server.db;
        let p = db.projects()?.remove(0);
        let current = db.charter(&p)?;
        ensure!(member(&current, &conn.remote_id().to_string()));
        let state = Inventory::new(db, &p, current.head())?;
        while let Ok((mut tx, mut rx)) = conn.accept_bi().await {
            let req: Request = serde_json::from_slice(&rx.read_to_end(65536).await?)?;
            ensure!(req.project == p);
            let (step, answer) = match req.query {
                Query::Index { .. } if self.fault == Fault::Deny => (Fault::Index, Answer::Denied),
                Query::Index { .. } => (
                    Fault::Index,
                    Answer::Index {
                        confirmation: None,
                        policy: None,
                        contacts: vec![],
                        summary: state.summary(),
                        supports_wake: true,
                        activity: vec![],
                    },
                ),
                Query::Page { index, objects } => (Fault::Page, state.answer(index, objects)?),
                Query::Records { ids } => (Fault::Records, Answer::Records(db.records(&p, &ids)?)),
                Query::Wake => (Fault::Wake, Answer::Acknowledged),
                Query::Blob { .. } => (Fault::Blob, Answer::Deferred),
            };
            if step == self.fault || matches!(self.fault, Fault::Revoke | Fault::Twice) {
                tx.write_all(b"{").await?;
                self.stalled.notify_one();
                conn.closed().await;
                return Ok(());
            }
            let refresh = matches!(
                (self.fault, step),
                (Fault::Refresh, Fault::Wake)
                    | (Fault::RefreshTwice, Fault::Records)
                    | (Fault::RefreshBlob, Fault::Blob)
            );
            let data = serde_json::to_vec(if refresh { &Answer::Refresh } else { &answer })?;
            if self.fault == Fault::Trickle && step == Fault::Records {
                // More than one idle period in total, never idle for a full period.
                for chunk in data.chunks(data.len().div_ceil(6)) {
                    sleep(GAP / 3).await;
                    tx.write_all(chunk).await?;
                }
            } else {
                tx.write_all(&data).await?;
            }
            tx.finish()?;
        }
        Ok(())
    }
}

impl ProtocolHandler for Interrupted {
    async fn accept(&self, conn: Connection) -> std::result::Result<(), AcceptError> {
        let first = self.connections.fetch_add(1, Ordering::SeqCst) == 0;
        if (self.fault == Fault::Busy && first) || self.fault == Fault::BusyTwice {
            conn.close(1u32.into(), b"busy");
            return Ok(());
        }
        if first || matches!(self.fault, Fault::Twice | Fault::RefreshTwice) {
            let _ = self.respond(conn).await;
            Ok(())
        } else {
            self.server.accept(conn).await
        }
    }
}

async fn exercise(fault: Fault) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = Store::open(dir.path().join("owner"), Identity::generate())?;
    let b = Store::open(dir.path().join("remote"), Identity::generate())?;
    let project = a.create(ProjectSpec::observe("Transfer", "Reconnect safely"))?;
    let invite = a.invite(
        &project,
        Grant {
            device: b.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    b.join(&a.identity().id(), &invite)?;
    b.ingest(&project, &a.records(&project, &a.record_ids(&project)?)?)?;
    let note = |title: &str, evidence| Action::Knowledge {
        note: Note {
            title: title.to_owned(),
            text: "A transfer".to_owned(),
            evidence,
            links: vec![],
            alternatives: vec![],
        },
    };
    let proof = b.put(&project, b"Result")?;
    b.append(&project, note("Remote", vec![proof.clone()]))?;
    a.append(&project, note("Local", vec![]))?;
    let client = Peer::loopback(a.clone(), 0).await?;
    let peer = Peer::loopback(b.clone(), 0).await?;
    let server = peer.server.clone();
    peer.close().await?;
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::from_bytes(&b.identity().transport()))
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr(std::net::SocketAddrV4::new(
            std::net::Ipv4Addr::LOCALHOST,
            0,
        ))?
        .bind()
        .await?;
    let address = Address {
        project: project.clone(),
        addr: EndpointAddr::new(endpoint.id()).with_ip_addr(endpoint.bound_sockets()[0]),
    };
    let connections = Arc::new(AtomicUsize::new(0));
    let stalled = Arc::new(Notify::new());
    let handler = Interrupted {
        server,
        fault,
        connections: connections.clone(),
        stalled: stalled.clone(),
    };
    let router = Router::builder(endpoint).accept(ALPN, handler).spawn();
    // An accelerated handshake timeout can trigger a valid retry before the
    // test server has even observed the request that triggers revocation.
    // Exercise these membership changes with the actual production idle
    // limit. The test still requires one connection and an eight-second cap.
    let idle = match fault {
        Fault::Deny | Fault::Revoke => IDLE,
        _ => GAP,
    };
    let run = client.pull_inner(&address, || 4096, idle);
    let count = || connections.load(Ordering::SeqCst);
    match fault {
        Fault::Deny => {
            let error = run.await.unwrap_err();
            assert!(error.to_string().contains("membership denied"));
            assert_eq!(count(), 1);
            assert_eq!(a.view(&project)?.knowledge.len(), 1);
        }
        Fault::Revoke => {
            tokio::pin!(run);
            tokio::select! {
                biased;
                _ = stalled.notified() => {}
                _ = &mut run => bail!("inventory ended before the first stalled response"),
            }
            assert_eq!(count(), 1, "a retry preceded revocation");
            a.revoke(&project, &b.identity().id())?;
            let error = run.await.unwrap_err();
            assert_eq!(error.to_string(), "peer is not a different enrolled device");
            assert_eq!(count(), 1, "a second connection used a revoked grant");
            assert_eq!(a.view(&project)?.knowledge.len(), 1);
            assert!(a.get(&project, &proof).is_err());
        }
        Fault::BusyTwice => {
            assert!(run.await.is_err());
            assert_eq!(count(), 2);
            assert!(a.get(&project, &proof).is_err());
        }
        Fault::RefreshTwice | Fault::RefreshBlob => {
            let error = run.await.unwrap_err();
            assert!(matches!(
                error.downcast_ref::<Retry>(),
                Some(Retry::PolicyChanged)
            ));
            assert_eq!(count(), if fault == Fault::RefreshBlob { 1 } else { 2 });
            assert!(a.get(&project, &proof).is_err());
        }
        Fault::Twice | Fault::Blob => {
            // Recovery gets the remainder of the outer deadline. An
            // interrupted artifact never causes a second request.
            assert!(timeout(GAP * 4, run).await.is_err());
            assert_eq!(count(), if fault == Fault::Blob { 1 } else { 2 });
            assert!(a.get(&project, &proof).is_err());
        }
        _ => {
            let progress = run.await?;
            let retry = fault != Fault::Trickle;
            assert_eq!(progress.reconnected, retry);
            assert_eq!(count(), if retry { 2 } else { 1 });
            assert_eq!(
                progress.events, 1,
                "a partially completed inventory must count once"
            );
            assert!(progress.changed);
            assert_eq!(a.view(&project)?.knowledge.len(), 2);
            if retry {
                assert_eq!(progress.objects, 1);
                assert_eq!(a.get(&project, &proof)?, b"Result");
            } else {
                assert_eq!(progress.deferred, 1);
            }
        }
    }
    client.close().await?;
    router.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn a_silent_first_handshake_refreshes_the_enrolled_contact() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let owner = Store::open(dir.path().join("owner"), Identity::generate())?;
    let member = Store::open(dir.path().join("member"), Identity::generate())?;
    let project = owner.create(ProjectSpec::observe("Onboarding", "Find the owner again"))?;
    let offer = owner.invite(
        &project,
        Grant {
            device: member.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    member.join(&owner.identity().id(), &offer)?;
    let server = Peer::loopback(owner, 0).await?;
    let good = server.address(&project);
    let first = Peer::loopback(member.clone(), 0).await?;
    first.pair(&good)?;
    first.close().await?;
    drop(first);
    let client = Peer::loopback(member.clone(), 0).await?;
    // Simulate a stale queued address. The port exists but never answers a
    // QUIC handshake. Only the saved address of the same owner can succeed.
    let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let stale = Address {
        project: project.clone(),
        addr: EndpointAddr::new(good.addr.id).with_ip_addr(silent.local_addr()?),
    };
    let progress = timeout(
        Duration::from_secs(5),
        client.pull_inner(&stale, || 4096, GAP),
    )
    .await
    .context("initial handshake blocked the refreshed ticket")??;
    assert!(progress.reconnected && progress.changed);
    assert_eq!(member.view(&project)?.spec.name, "Onboarding");
    client.close().await?;
    server.close().await
}

#[tokio::test]
async fn occupied_peer_retries_once_without_sending_artifact_requests() -> Result<()> {
    for stage in [Fault::Busy, Fault::BusyTwice] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}

#[tokio::test]
async fn stalled_control_streams_recover_once_without_repeating_artifacts() -> Result<()> {
    for stage in [Fault::Page, Fault::Records, Fault::Wake, Fault::Index] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}

#[tokio::test]
async fn a_new_membership_can_refresh_once_and_only_before_artifacts() -> Result<()> {
    for stage in [Fault::Refresh, Fault::RefreshTwice, Fault::RefreshBlob] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}

#[tokio::test]
async fn denial_and_revocation_never_retry_a_stale_grant() -> Result<()> {
    for stage in [Fault::Deny, Fault::Revoke] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}

#[tokio::test]
async fn progress_refreshes_idle_timer_and_artifacts_keep_the_original_deadline() -> Result<()> {
    for stage in [Fault::Trickle, Fault::Blob, Fault::Twice] {
        timeout(Duration::from_secs(8), exercise(stage)).await??;
    }
    Ok(())
}

#[tokio::test]
async fn invitation_invalidates_the_snapshot_but_revocation_denies_the_request() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let owner = Store::open(dir.path().join("owner"), Identity::generate())?;
    let caller = Store::open(dir.path().join("caller"), Identity::generate())?;
    let project = owner.create(ProjectSpec::observe("Pairing", "Join two devices"))?;
    let invite = |identity: &Identity| {
        owner.invite(
            &project,
            Grant {
                device: identity.device(),
                role: Role::Contributor,
                trusted: false,
                expires: 0,
            },
            600,
        )
    };
    caller.join(&owner.identity().id(), &invite(caller.identity())?)?;
    let server = Peer::loopback(owner.clone(), 0).await?;
    let client = Peer::loopback(caller.clone(), 0).await?;
    let exchange = Exchange {
        db: caller.clone(),
        conn: client
            .router
            .endpoint()
            .connect(server.addr(), ALPN)
            .await?,
        project: project.clone(),
        idle: Some(Duration::from_secs(4)),
    };
    let index = || -> Result<Query> {
        Ok(Query::Index {
            challenge: None,
            head: caller.charter(&project)?.head(),
            contact: Box::new(client.server.sign_address(client.address(&project))),
            known: Map::new(),
        })
    };
    // Hold the next request until a concurrent invite advances the policy.
    for query in [
        Query::Wake,
        Query::Page {
            index: 0,
            objects: false,
        },
        Query::Records {
            ids: owner.record_ids(&project)?,
        },
        Query::Blob {
            id: "0".repeat(64),
            remaining: 4096,
        },
    ] {
        assert!(matches!(
            exchange.send(index()?).await?,
            Answer::Index { .. }
        ));
        invite(&Identity::generate())?;
        assert!(matches!(exchange.send(query).await?, Answer::Refresh));
    }
    assert!(matches!(
        exchange.send(index()?).await?,
        Answer::Index { .. }
    ));
    owner.revoke(&project, &caller.identity().id())?;
    assert!(matches!(exchange.send(Query::Wake).await?, Answer::Denied));
    exchange.conn.close(0u32.into(), b"done");
    client.close().await?;
    server.close().await?;
    Ok(())
}
