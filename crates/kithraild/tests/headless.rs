//! Real daemon-to-daemon onboarding with no graphical session or credentials.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Node {
    dir: tempfile::TempDir,
    service: Child,
}
impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.service.kill();
        let _ = self.service.wait();
    }
}
fn app(dir: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_kithraild"));
    c.current_dir(dir)
        .arg("--home")
        .arg(dir.join("profile"))
        .arg("--key-file")
        .arg(dir.join("key"));
    c
}
impl Node {
    fn start() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let inventory = app(dir.path()).args(["doctor", "--verify"]).output()?;
        ensure!(inventory.status.success(), "inspection failed");
        assert!(!dir.path().join("profile").exists() && !dir.path().join("key").exists());
        let service = app(dir.path()).args(["serve", "--loopback"]).spawn()?;
        let mut s = Self { dir, service };
        let start = Instant::now();
        while kithrail_protocol::rpc(&s.dir.path().join("profile"), &json!({"op":"identity"}))
            .is_err()
        {
            ensure!(
                start.elapsed().as_secs() < 20 && s.service.try_wait()?.is_none(),
                "headless service unavailable"
            );
            thread::sleep(Duration::from_millis(50));
        }
        Ok(s)
    }
    fn invoke(&self, args: &[&str], input: Option<&Value>) -> Result<Value> {
        let mut child = app(self.dir.path())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(input) = input {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(&serde_json::to_vec(input)?)?;
        }
        let result = child.wait_with_output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(serde_json::from_slice(&result.stdout)?)
    }
    fn run(&self, args: &[&str]) -> Result<Value> {
        self.invoke(args, None)
    }
    fn wait_for_scope(&self, project: &str) -> Result<Value> {
        // Inspection of project scope must work even while a sensor is
        // unavailable. Wait only for the signed project inventory here.
        let started = Instant::now();
        let profile = self.dir.path().join("profile");
        let request = json!({"op": "status", "project": project});
        loop {
            let status = kithrail_protocol::rpc(&profile, &request)?;
            let metadata = status["view"]["spec"]["name"]
                .as_str()
                .is_some_and(|s| !s.is_empty());
            if metadata {
                let scope = self.run(&["scope", project])?;
                ensure!(
                    scope["architecture"] == std::env::consts::ARCH,
                    "wrong architecture in scope"
                );
                return Ok(scope);
            }
            if started.elapsed() >= Duration::from_secs(25) {
                let link = status["links"]
                    .as_object()
                    .and_then(|links| links.values().find(|link| link["project"] == project));
                anyhow::bail!(
                    "project inventory timed out, link={:?}",
                    link.map(|l| (
                        &l["online"],
                        &l["pulling_since"],
                        &l["last_pull_ms"],
                        &l["error"]
                    ))
                );
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn wait_for_capacity(&self, project: &str) -> Result<()> {
        let started = Instant::now();
        let profile = self.dir.path().join("profile");
        let request = json!({"op": "status", "project": project});
        loop {
            let status = kithrail_protocol::rpc(&profile, &request)?;
            let health = &status["health"];
            assert_eq!(health["arch"], std::env::consts::ARCH);
            assert_eq!(health["os"], std::env::consts::OS);
            let cores = health["cores"].as_u64().context("processor reading")?;
            let total = health["total_mib"].as_u64().context("memory reading")?;
            let free = health["free_mib"]
                .as_u64()
                .context("available memory reading")?;
            if total > 0 && cores > 0 {
                ensure!(free <= total, "inconsistent memory reading");
                return Ok(());
            }
            ensure!(
                started.elapsed() < Duration::from_secs(25),
                "no fresh daemon reading, cores={cores}, total_mib={total}, free_mib={free}"
            );
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn idle_benchmark_limit_does_not_enable_work_or_change_account_limits() -> Result<()> {
    let node = Node::start()?;
    let original = node.run(&["status"])?;
    let mut expected = original["contribution"].clone();
    assert_eq!(expected["enabled"], false);
    assert_eq!(expected["idle_benchmarks"], 0);
    assert!(
        node.run(&["concurrency", "--idle-benchmarks", "25"])
            .is_err()
    );
    let changed = node.run(&["concurrency", "--idle-benchmarks", "3"])?;
    assert_eq!(changed["idle_benchmarks"], 3);
    assert_eq!(changed["starts_in_last_day"], 0);
    assert_eq!(node.run(&["concurrency"])?, changed);
    expected["idle_benchmarks"] = json!(3);
    let snapshot = node.run(&["status"])?;
    assert_eq!(snapshot["contribution"], expected);
    assert_eq!(snapshot["accounts"], original["accounts"]);
    node.run(&["concurrency", "--idle-benchmarks", "0"])?;
    assert_eq!(
        node.run(&["status"])?["contribution"],
        original["contribution"]
    );
    Ok(())
}

#[test]
fn checked_join_and_explicit_headless_authorization() -> Result<()> {
    let owner = Node::start()?;
    let peer = Node::start()?;
    let project = owner.run(&["create", "--name", "Hub"])?;
    let p = project["project"].as_str().context("project")?;
    let private = owner.run(&["create", "--name", "Another project"])?;
    let other = private["project"].as_str().unwrap();
    let me = owner.run(&["identity"])?;
    let device = peer.run(&["identity"])?;
    let recipient = device["id"].as_str().unwrap();
    let signer = me["id"].as_str().unwrap();
    assert!(
        owner
            .invoke(
                &["invite", p, "--recipient", signer, "--days", "1"],
                Some(&device)
            )
            .is_err()
    );
    let offer = owner.invoke(
        &[
            "invite",
            p,
            "--recipient",
            recipient,
            "--role",
            "executor",
            "--trusted",
            "--days",
            "1",
        ],
        Some(&device),
    )?;
    assert!(
        peer.invoke(&["join", "--owner", recipient], Some(&offer))
            .is_err()
    );
    let accept = |handoff: &Value| peer.invoke(&["join", "--owner", signer], Some(handoff));
    let mut broken = offer.clone();
    broken["ticket"] = owner.run(&["ticket", other])?;
    assert!(broken["ticket"].is_string());
    let failure = accept(&broken).unwrap_err();
    ensure!(
        failure.to_string().contains("another project"),
        "unexpected error {failure}"
    );
    broken["ticket"] = json!("unreadable");
    assert!(accept(&broken).is_err());
    assert_eq!(peer.run(&["status"])?["projects"], json!([]));
    assert_eq!(accept(&offer)?["project"], p);
    let scope = peer.wait_for_scope(p)?;
    assert_eq!(scope["spec"]["name"], "Hub");
    assert_eq!(scope["membership"]["role"], "executor");
    assert_eq!(scope["membership"]["trusted"], true);
    assert_eq!(scope["local_work_enabled"], false);
    assert!(peer.run(&["scope", other]).is_err());
    let hash = scope["spec_hash"].as_str().unwrap();
    assert!(
        peer.run(&["enroll", p, "--spec", "old", "--validate"])
            .unwrap_err()
            .to_string()
            .contains("incorrect hash")
    );
    assert!(
        peer.run(&["enroll", p, "--spec", hash, "--snapshot"])
            .is_err()
    );
    // Sizing a team really does require a fresh, usable memory reading.
    peer.wait_for_capacity(p)?;
    let failure = peer
        .run(&["enroll", p, "--spec", hash, "--team"])
        .unwrap_err();
    ensure!(
        failure.to_string().contains("one-time allowance"),
        "unexpected team enrollment error {failure}"
    );
    assert!(
        peer.run(&[
            "enroll",
            p,
            "--spec",
            hash,
            "--worker",
            "qwen3-0.6b-q8=implement"
        ])
        .is_err()
    );
    assert_eq!(peer.run(&["scope", p])?["local_work_enabled"], false);
    owner.run(&["revoke", p, "--device", recipient])?;
    let start = Instant::now();
    while !peer.run(&["status"])?["projects"]
        .as_array()
        .unwrap()
        .is_empty()
    {
        ensure!(start.elapsed().as_secs() < 25, "revocation delayed");
        thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

#[test]
fn explicit_publisher_scope_and_revocable_designation() -> Result<()> {
    let owner = Node::start()?;
    let next = Node::start()?;
    let signer = owner.run(&["identity"])?;
    let device = next.run(&["identity"])?;
    let owner_id = signer["id"].as_str().unwrap();
    let recipient = device["id"].as_str().unwrap();
    // These are disposable synthetic repository IDs. No App key is configured
    // or read and no GitHub call is made.
    let request = json!({"op":"create","spec":{"name":"Private publisher trial","version":1,"publish":true,
        "repos":[{"name":"fixture","remote":"testing/fixture","branch":"main","revision":"1".repeat(40),"inputs":["src"]}],
        "checks":[{"repo":"fixture","name":"fixture","argv":["true"]}]}});
    let record = owner.invoke(&["request"], Some(&request))?;
    let project = record["project"].as_str().unwrap();
    let show = || owner.run(&["publisher", "show", project]);
    let state = show()?;
    assert_eq!(state["project_enabled"], true);
    assert_eq!(state["policy_enabled"], false);
    assert!(state["local"].is_null());
    let peer = owner.invoke(
        &[
            "invite",
            project,
            "--recipient",
            recipient,
            "--role",
            "maintainer",
            "--trusted",
            "--days",
            "0",
        ],
        Some(&device),
    )?;
    next.invoke(&["join", "--owner", owner_id], Some(&peer))?;
    let grant = |snapshot: &Value| {
        owner.run(&[
            "publisher",
            "designate",
            project,
            owner_id,
            "--allow-github",
            "--state",
            snapshot["state"].as_str().unwrap(),
        ])
    };
    assert!(grant(&state).is_err());
    let active = grant(&show()?)?;
    assert_eq!(active["policy_enabled"], true);
    assert_eq!(active["local_valid"], false);
    let active_id = active["state"].as_str().unwrap();
    assert!(
        owner
            .run(&[
                "publisher",
                "designate",
                project,
                recipient,
                "--state",
                active_id
            ])
            .is_err()
    );
    let disabled = owner.run(&[
        "publisher",
        "designate",
        project,
        owner_id,
        "--state",
        active_id,
    ])?;
    assert_eq!(disabled["policy_enabled"], false);
    let s = disabled["state"].as_str().unwrap();
    assert!(
        owner
            .run(&["publisher", "designate", project, recipient, "--state", s])
            .is_err()
    );
    let moved = owner.run(&[
        "publisher",
        "designate",
        project,
        recipient,
        "--state",
        s,
        "--previous-access-removed",
    ])?;
    assert_eq!(moved["publisher"], recipient);
    assert_eq!(moved["designated_here"], false);
    assert_eq!(moved["policy_enabled"], false);
    assert!(owner.run(&["publisher", "withdraw", project]).is_err());
    let launch = Instant::now();
    loop {
        if let Ok(current) = next.run(&["publisher", "show", project])
            && current["state"] == moved["state"]
        {
            assert_eq!(current["designated_here"], true);
            assert!(
                next.run(&[
                    "publisher",
                    "designate",
                    project,
                    recipient,
                    "--state",
                    current["state"].as_str().unwrap(),
                    "--allow-github"
                ])
                .is_err()
            );
            break;
        }
        ensure!(
            launch.elapsed() < Duration::from_secs(25),
            "transfer did not propagate"
        );
        thread::sleep(Duration::from_millis(150));
    }
    Ok(())
}
