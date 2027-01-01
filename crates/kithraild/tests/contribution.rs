//! Disposable observers with no external services, provider credentials or wallets.
use anyhow::{Context, Result, ensure};
use kithrail_core::*;
use kithrail_identity::{Identity, Signed};
use kithrail_runtime::Runtime;
use kithrail_store::Store;
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
    time::Duration,
};

fn run(dir: &Path, args: &[&str]) -> Result<Output> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kithraild"));
    cmd.env_clear();
    #[cfg(windows)]
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    Ok(cmd
        .current_dir(dir)
        .arg("--home")
        .arg(dir)
        .arg("contribution")
        .args(args)
        .output()?)
}
fn ok(dir: &Path, args: &[&str]) -> Result<Value> {
    let result = run(dir, args)?;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(serde_json::from_slice(&result.stdout)?)
}

fn create(db: &Store, block: bool, peer: Option<&Store>) -> Result<(Id, Id)> {
    let p = db.create(ProjectSpec::observe(
        "Private notice",
        "Keep the original station order",
    ))?;
    if let Some(peer) = peer {
        let invite = db.invite(
            &p,
            Grant {
                device: peer.identity().device(),
                role: Role::Contributor,
                trusted: false,
                expires: 0,
            },
            600,
        )?;
        peer.join(&db.identity().id(), &invite)?;
    }
    let append = |action| db.append(&p, action);
    let mut agents = Vec::new();
    for i in 0..3 {
        let agent = Agent {
            generation: None,
            weight_license: None,
            node: db.identity().id(),
            provider: "local".into(),
            model: format!("private-model-{i}"),
            family: "local".into(),
            profile: Profile {
                personality: None,
                name: format!("Private Observer{i}"),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
            capabilities: ["implement".to_owned(), "review".to_owned()].into(),
            context: 8192,
        };
        agents.push(agent.id());
        append(Action::Profile { agent })?;
    }
    append(Action::Objective {
        id: "notice".into(),
        title: "Prepare a private timetable".into(),
        priority: Priority::Directed,
        revision: 1,
    })?;
    append(Action::Plan {
        objective: "notice".into(),
        revision: 1,
        tasks: vec![Work {
            key: "order".into(),
            domain: "rail".into(),
            title: "Check the station list".into(),
            criteria: vec!["Keep the original order of stations".into()],
            depends: vec![],
            risk: Risk::Routine,
            needs: Needs::default(),
        }],
    })?;
    append(Action::Claim {
        basis: None,
        task: task_id("notice", 1, "order"),
        agent: agents[0].clone(),
        attempt: "draft".into(),
        score: 50,
        until: now() + 240,
    })?;
    append(Action::Start {
        attempt: "draft".into(),
    })?;
    append(Action::Submit {
        rebased_from: None,
        attempt: "draft".into(),
        artifact: db.put(&p, b"confidential artifact")?,
        changes: Default::default(),
        coauthors: Default::default(),
        usage: Usage::default(),
    })?;
    let c = db.view(&p)?.attempts["draft"]
        .result
        .clone()
        .context("no proposal")?;
    append(Action::Validate {
        candidate: c.clone(),
        checks: vec![Finding {
            failure: None,
            check: "scope".into(),
            proof: db.put(&p, b"private proof")?,
            passed: true,
        }],
    })?;
    for reviewer in &agents[1..] {
        append(Action::Review {
            candidate: c.clone(),
            reviewer: reviewer.clone(),
            approve: !block,
            blocking: block,
            evidence: if block {
                "Station order differs from the weekday timetable when arrival times tie."
            } else {
                "Checked that the station order matches the weekday timetable."
            }
            .into(),
            reruns: vec![],
            suggestion: None,
        })?;
        if block {
            break;
        }
    }
    Ok((p, c))
}

#[test]
fn blocking_review_has_a_durable_credit_record_without_approving_the_change() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = Store::open(temp.path().join("records.sqlite"), Identity::generate())?;
    let (project, candidate) = create(&db, true, None)?;
    let issuer = db.identity().id();
    let statement = db.view(&project)?.contribution(&issuer, &candidate)?;
    assert_eq!(statement.gate, Gate::Rejected);
    assert_eq!(statement.repository_receipts, 0);
    assert_eq!(
        statement
            .parts
            .iter()
            .map(|part| part.kind)
            .collect::<Vec<_>>(),
        [
            ContributionKind::Authored,
            ContributionKind::ChecksPassed,
            ContributionKind::Blocked
        ]
    );
    assert_ne!(
        statement.parts[0].participant,
        statement.parts[2].participant
    );
    let signed = db.identity().sign(CONTRIBUTION_DOMAIN, statement);
    signed.verify(CONTRIBUTION_DOMAIN, &issuer)?;
    db.rebuild(&project)?;
    assert_eq!(
        db.view(&project)?.contribution(&issuer, &candidate)?,
        signed.value
    );
    assert!(
        db.append(
            &project,
            Action::Accept {
                candidate,
                receipts: vec![]
            }
        )
        .is_err()
    );
    Ok(())
}

async fn wait_for_control(home: &Path) -> Result<()> {
    for _ in 0..100 {
        if kithrail_protocol::rpc(home, &json!({"op":"identity"})).is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    anyhow::bail!("control socket did not open");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_can_compare_an_observation_until_its_grant_is_revoked() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    #[cfg(windows)]
    kithrail_windows::create_dir(&profile)?;
    #[cfg(unix)]
    fs::create_dir(&profile)?;
    let home = profile.as_path();
    let owner = Store::open(home.join("owner.sqlite"), Identity::generate())?;
    let peer = Store::open(home.join("peer.sqlite"), Identity::generate())?;
    let (project, candidate) = create(&owner, true, Some(&peer))?;
    let history = owner.records(&project, &owner.record_ids(&project)?)?;
    peer.ingest(&project, &history)?;
    let issuer = owner.identity().id();
    let observation = owner.view(&project)?.contribution(&issuer, &candidate)?;
    let scope = observation.scope.clone();
    let receipt = owner.identity().sign(CONTRIBUTION_DOMAIN, observation);
    fs::write(home.join("owner.receipt"), serde_json::to_vec(&receipt)?)?;
    let rt = Runtime::new(peer.clone(), home.into(), None)?;
    let server = tokio::spawn(rt.clone().serve());
    wait_for_control(home).await?;
    let listing = ok(home, &["list", &project])?;
    assert_eq!(listing["candidates"][0]["missing_locally"], 2);
    assert_eq!(listing["candidates"][0]["gate"], "rejected");
    let verify = [
        "verify",
        "owner.receipt",
        "--issuer",
        &issuer,
        "--scope",
        &scope,
    ];
    let mut compare = verify.to_vec();
    compare.extend(["--project", &project, "--candidate", &candidate]);
    let result = ok(home, &compare)?;
    assert_eq!(result["checked_local_projection"], true);
    assert_eq!(result["checks_reproduced"], false);
    assert_eq!(result["payment_authorized"], false);
    owner.revoke(&project, &peer.identity().id())?;
    peer.update(&project, &owner.charter(&project)?)?;
    assert!(!run(home, &compare)?.status.success());
    assert!(!run(home, &["list", &project])?.status.success());
    let export = ["export", &project, &candidate, "--output", "denied.receipt"];
    assert!(!run(home, &export)?.status.success());
    assert!(!home.join("denied.receipt").exists());
    assert_eq!(ok(home, &verify)?["receipt"], receipt.hash());
    rt.stop.cancel();
    server.await??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signed_snapshot_stays_private_and_does_not_authorize_work() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    #[cfg(windows)]
    kithrail_windows::create_dir(&profile)?;
    #[cfg(unix)]
    fs::create_dir(&profile)?;
    let home = profile.as_path();
    let db = Store::open(home.join("records.sqlite"), Identity::generate())?;
    let (project, candidate) = create(&db, false, None)?;
    let rt = Runtime::new(db.clone(), home.into(), None)?;
    let server = tokio::spawn(rt.clone().serve());
    wait_for_control(home).await?;
    let original = db.record_ids(&project)?;
    let listing = ok(home, &["list", &project])?;
    assert_eq!(listing["candidates"][0]["candidate"], candidate);
    assert_eq!(listing["candidates"][0]["referenced_objects"], 2);
    assert_eq!(listing["candidates"][0]["missing_locally"], 0);
    assert_eq!(
        ok(home, &["list", &project, "--after", &candidate])?["candidates"],
        json!([])
    );
    let export = ["export", &project, &candidate, "--output", "work.json"];
    let summary = ok(home, &export)?;
    assert_eq!(summary["gate_at_issue"], "approved");
    assert_eq!(summary["repository_receipts"], 0);
    assert_eq!(summary["contributions"], 4);
    assert!(!run(home, &export)?.status.success());
    let path = home.join("work.json");
    #[cfg(windows)]
    kithrail_windows::check_private(&path, false)?;
    #[cfg(unix)]
    assert_eq!(path.metadata()?.permissions().mode() & 0o777, 0o600);
    let data = fs::read_to_string(&path)?;
    let receipt: Signed<ContributionStatement> = serde_json::from_str(&data)?;
    let payload = serde_json::to_string(&receipt.value)?;
    for private in [
        "private",
        "station",
        "timetable",
        "confidential",
        "local",
        "Private",
        &project,
        &candidate,
    ] {
        assert!(!payload.contains(private), "leaked {private}");
    }
    let issuer = db.identity().id();
    let scope = db.view(&project)?.contribution_scope();
    assert_eq!(listing["issuer"], issuer);
    assert_eq!(listing["scope"], scope);
    let verify = [
        "verify",
        "work.json",
        "--issuer",
        &issuer,
        "--scope",
        &scope,
    ];
    let mut live = verify.to_vec();
    live.extend(["--project", &project, "--candidate", &candidate]);
    assert_eq!(ok(home, &live)?["receipt"], receipt.hash());
    assert_eq!(db.record_ids(&project)?, original);
    assert!(
        !run(
            home,
            &[
                "verify",
                "work.json",
                "--issuer",
                &digest(&"wrong"),
                "--scope",
                &scope
            ]
        )?
        .status
        .success()
    );
    assert!(
        !run(
            home,
            &[
                "verify",
                "work.json",
                "--issuer",
                &issuer,
                "--scope",
                &digest(&"another")
            ]
        )?
        .status
        .success()
    );
    let mut altered = serde_json::to_value(&receipt)?;
    altered["value"]["gate"] = json!("published");
    fs::write(home.join("altered.json"), serde_json::to_vec(&altered)?)?;
    assert!(
        !run(
            home,
            &[
                "verify",
                "altered.json",
                "--issuer",
                &issuer,
                "--scope",
                &scope
            ]
        )?
        .status
        .success()
    );
    db.append(
        &project,
        Action::Accept {
            candidate: candidate.clone(),
            receipts: vec![],
        },
    )?;
    assert!(!run(home, &live)?.status.success());
    db.append(
        &project,
        Action::Reopen {
            task: task_id("notice", 1, "order"),
            round: 0,
            accepted: Some(candidate.clone()),
            reason: "The stations were provided in the wrong order".into(),
        },
    )?;
    assert!(!run(home, &live)?.status.success());
    let stale = ok(
        home,
        &["export", &project, &candidate, "--output", "history.json"],
    )?;
    assert_eq!(stale["gate_at_issue"], "stale");
    assert_eq!(stale["current_at_issue"], false);
    rt.stop.cancel();
    server.await??;
    assert_eq!(ok(home, &verify)?["checked_local_projection"], false);
    // Optional disposable test vector for separately built protocol readers.
    // The observer and all of its records above are freshly generated fixtures.
    if let Some(output) = std::env::var_os("KITHRAIL_TEST_RECEIPT_OUT") {
        kithrail_store::save_private(Path::new(&output), data.as_bytes())?;
    }
    Ok(())
}
