//! Volume rehearsal only. An elapsed week is a separate three-process test.
//! Keys, encrypted profiles and transport addresses exist for this test only.
use anyhow::{Context, Result, ensure};
use kithrail_core::{Action, Grant, Id, Note, ProjectSpec, Role, digest, now};
use kithrail_identity::{Identity, Record};
use kithrail_store::Store;
use kithrail_sync::Peer;
use serde_json::json;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

const LIMIT: u64 = 256 * 1024 * 1024;
const DAY: usize = 24 * 60;
const WEEK: usize = 7 * DAY;

fn measure(root: &Path) -> Result<u64> {
    let mut bytes = 0;
    for item in fs::read_dir(root)? {
        let entry = item?;
        let t = entry.file_type()?;
        if t.is_dir() {
            bytes += measure(&entry.path())?
        } else if t.is_file() {
            bytes += entry.metadata()?.len()
        }
    }
    ensure!(
        bytes <= LIMIT,
        "the measured profiles and recovery copies exceeded 256 MiB ({bytes} bytes)"
    );
    Ok(bytes)
}

fn decision(i: usize) -> Action {
    Action::Knowledge {
        note: Note {
            title: format!("Durable decision {i}"),
            text: format!(
                "Preserve this choice for historyentry{i}. Reference {}",
                digest(&("history", i))
            ),
            evidence: vec![],
            alternatives: vec![],
            links: vec![],
        },
    }
}

/// Append the first event with the ordinary writer. Feed signed continuations
/// into the same bounded, signature-verifying ingest path used by a peer.
/// This measures retained history and settlement-independent recovery, not
/// per-request RPC latency or the cost of 10,080 separate local transactions.
fn fill(db: &Store, project: &str, first: usize, last: usize) -> Result<u64> {
    let mut head = db.append(project, decision(first))?;
    let mut bytes = serde_json::to_vec(&head)?.len() as u64;
    let mut pending = Vec::new();
    for i in first + 1..=last {
        let mut next = head.value.clone();
        next.seq += 1;
        next.lamport += 1;
        next.parents = vec![head.hash()];
        next.time = now();
        next.action = decision(i);
        head = db.identity().sign("event", next);
        bytes += serde_json::to_vec(&head)?.len() as u64;
        pending.push(head.clone());
        if pending.len() == 240 || i == last {
            ensure!(
                db.ingest(project, &pending)? == pending.len(),
                "record not committed exactly once"
            );
            pending.clear();
        }
    }
    Ok(bytes)
}

/// A debug build can exceed the normal QUIC session limit during signature
/// verification. Keep that limit. Reconnect only after actual durable
/// progress and report every required reconnect.
async fn receive(
    db: &Store,
    client: &Peer,
    server: &Peer,
    project: &str,
    expected: usize,
) -> Result<(u32, u32)> {
    ensure!(
        client.loopback_only() && server.loopback_only(),
        "private loopback required"
    );
    let address = server.address(project);
    client.pair(&address)?;
    let mut reconnects = 0u32;
    let mut retries = 0u32;
    loop {
        let before = db.record_ids(project)?.len();
        let result = client.pull(&address).await;
        let after = db.record_ids(project)?.len();
        match result {
            Ok(progress) => {
                ensure!(
                    after == expected && progress.events == after - before,
                    "partial or duplicate inventory"
                );
                reconnects += u32::from(progress.reconnected);
                break;
            }
            Err(e) if retries < 8 && after > before && e.is::<tokio::time::error::Elapsed>() => {
                retries += 1;
                eprintln!("resuming from {after}/{expected} signed records after session deadline");
            }
            Err(e) => return Err(e.context(format!("receiving {after}/{expected} signed records"))),
        }
    }
    let repeat = client.pull(&address).await?;
    ensure!(
        repeat.events == 0 && repeat.event_pages == 0,
        "identical inventory was transferred twice"
    );
    Ok((reconnects + u32::from(repeat.reconnected), retries))
}

fn verify(
    db: &Store,
    project: &str,
    expected: &[Id],
    projection: &str,
    count: usize,
) -> Result<()> {
    let v = db.view(project)?;
    ensure!(
        db.projects()? == [project] && db.pending(project)? == 0 && v.conflicts.is_empty(),
        "unauthorized, pending or conflicting records"
    );
    ensure!(
        v.knowledge.len() == count
            && digest(&v) == projection
            && db.record_ids(project)? == expected,
        "authorized decision history does not match"
    );
    for i in [1, count / 2, count] {
        let hits = db.search_notes(&v, &format!("historyentry{i}"), 512)?;
        ensure!(
            hits.len() == 1
                && hits[0].title == format!("Durable decision {i}")
                && v.knowledge.contains_key(&hits[0].id),
            "indexed lookup failed at decision {i}"
        );
    }
    Ok(())
}

async fn rehearsal(count: usize, step: usize) -> Result<()> {
    let start = Instant::now();
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let open = |name: &str| Store::open(root.join(name), Identity::generate());
    let owner = open("owner")?;
    let mirror = open("mirror")?;
    let offline = open("offline")?;
    let project = owner.create(ProjectSpec::observe(
        "History",
        "Check signed memory availability.",
    ))?;
    let private = owner.create(ProjectSpec::observe("Unrelated", "Keep this private."))?;
    for peer in [&mirror, &offline] {
        let invitation = owner.invite(
            &project,
            Grant {
                device: peer.identity().device(),
                role: Role::Contributor,
                trusted: false,
                expires: 0,
            },
            600,
        )?;
        peer.join(&owner.identity().id(), &invitation)?;
    }
    let offline_key = offline.identity().clone();
    ensure!(
        offline.record_ids(&project)?.is_empty(),
        "offline member received project events"
    );
    drop(offline);
    let sender = Peer::loopback(owner.clone(), 0).await?;
    let receiver = Peer::loopback(mirror.clone(), 0).await?;
    ensure!(
        receiver.pull(&sender.address(&private)).await.is_err(),
        "unrelated project visible"
    );
    let initial = measure(root)?;
    let mut peak = initial;
    let mut count_signed_bytes = 0;
    let mut reconnects = 0;
    let mut retries = 0;
    for first in (1..=count).step_by(step) {
        let last = (first + step - 1).min(count);
        count_signed_bytes += fill(&owner, &project, first, last)?;
        let ids = owner.record_ids(&project)?;
        ensure!(
            ids.len() == last + 1 && owner.pending(&project)? == 0,
            "owner history incomplete"
        );
        let (resumes, attempts) = receive(&mirror, &receiver, &sender, &project, ids.len()).await?;
        reconnects += resumes;
        retries += attempts;
        ensure!(
            mirror.record_ids(&project)? == ids,
            "periodic synchronization mismatch"
        );
        let bytes = measure(root)?;
        peak = peak.max(bytes);
        println!(
            "{}",
            json!({"decisions":last,"elapsed_ms":start.elapsed().as_millis(),"logical_bytes":bytes})
        );
    }
    let ids = owner.record_ids(&project)?;
    let projection = digest(&owner.view(&project)?);
    verify(&mirror, &project, &ids, &projection, count)?;
    let mirror_key = mirror.identity().clone();
    let mut repeat: Vec<Record> = owner.records(
        &project,
        &ids.iter().skip(1).step_by(137).cloned().collect::<Vec<_>>(),
    )?;
    repeat.push(
        owner
            .records(&project, &ids[count..])?
            .pop()
            .context("missing last record")?,
    );
    repeat.reverse();
    // No original endpoint is live during the offline member's catch-up.
    sender.close().await?;
    receiver.close().await?;
    drop((receiver, sender, owner, mirror));
    let replay_start = Instant::now();
    let mirror = Store::open(root.join("mirror"), mirror_key.clone())?;
    let offline = Store::open(root.join("offline"), offline_key.clone())?;
    ensure!(
        offline.record_ids(&project)?.is_empty(),
        "offline state changed"
    );
    let source = Peer::loopback(mirror.clone(), 0).await?;
    let recipient = Peer::loopback(offline.clone(), 0).await?;
    let (resumes, attempts) = receive(&offline, &recipient, &source, &project, ids.len()).await?;
    let catch_up_ms = replay_start.elapsed().as_millis();
    ensure!(
        offline.ingest(&project, &repeat)? == 0,
        "redelivered signatures changed the record count"
    );
    verify(&offline, &project, &ids, &projection, count)?;
    recipient.close().await?;
    source.close().await?;
    drop((recipient, source, mirror));
    let live = measure(root)?;
    peak = peak.max(live);
    let snapshot = root.join("sealed");
    let begin_backup = Instant::now();
    offline.backup(&snapshot)?;
    let backup_ms = begin_backup.elapsed().as_millis();
    let backup_bytes = snapshot.metadata()?.len();
    let recovered = root.join("recovery");
    fs::copy(&snapshot, &recovered)?;
    ensure!(
        Store::open_backup(&recovered, mirror_key).is_err(),
        "another member opened a private backup"
    );
    let begin_restore = Instant::now();
    let restored = Store::open_backup(&recovered, offline_key)?;
    restored.prepare_restore()?;
    verify(&restored, &project, &ids, &projection, count)?;
    let recovered_ms = begin_restore.elapsed().as_millis();
    peak = peak.max(measure(root)?);
    println!(
        "{}",
        json!({
            "result":"passed","mode":"signed_history_volume","decisions":count,
            "event_ids":ids.len(),"duplicate_records":repeat.len(),"sealed_backup_bytes":backup_bytes,
            "signed_note_json_bytes":count_signed_bytes,"baseline_bytes":initial,"profile_bytes":live,
            "observed_peak_with_backup_and_restore":peak,"reconnections":reconnects+resumes,
            "session_deadlines":retries+attempts,"offline_catch_up_ms":catch_up_ms,
            "backup_ms":backup_ms,"verify_restore_ms":recovered_ms,"elapsed_ms":start.elapsed().as_millis(),
            "clock_soak":false,"debug_assertions":cfg!(debug_assertions)
        })
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_member_recovers_from_a_restarted_peer_without_the_owner() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), rehearsal(36, 18)).await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "private seven-day decision volume with encrypted recovery, not a seven-day clock test"]
async fn weekly_history_volume() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30 * 60), rehearsal(WEEK, DAY)).await?
}
