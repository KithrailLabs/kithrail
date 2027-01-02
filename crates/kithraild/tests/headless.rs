//! Real daemon-to-daemon onboarding with no graphical session or credentials.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

// Run the exact argument order written to the personal service. Test only
// missing profiles, so neither platform accounts nor a keyring are needed.
#[test]
fn service_stops_without_replacing_a_moved_profile() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let home = dir.path().canonicalize()?;
    let profile = home.join("moved profile");
    for transport in ["--offline", "--resume-network"] {
        let output = Command::new(env!("CARGO_BIN_EXE_kithraild"))
            .current_dir(&home)
            .env_remove("KITHRAIL_HOME")
            .env_remove("KITHRAIL_KEY_FILE")
            .arg("--home")
            .arg(&profile)
            .args(["serve", "--existing-profile", transport])
            .output()?;
        ensure!(output.status.success(), "service did not stop cleanly");
        ensure!(
            !profile.try_exists()?,
            "service recreated a missing profile"
        );
    }
    let key = home.join("unrelated.key");
    let rejected = Command::new(env!("CARGO_BIN_EXE_kithraild"))
        .current_dir(&home)
        .env_remove("KITHRAIL_HOME")
        .env("KITHRAIL_KEY_FILE", &key)
        .arg("--home")
        .arg(&profile)
        .args(["serve", "--existing-profile", "--offline"])
        .output()?;
    ensure!(!rejected.status.success() && !profile.try_exists()? && !key.try_exists()?);
    Ok(())
}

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
        let report: Value = serde_json::from_slice(&inventory.stdout)?;
        assert_eq!(report["verify"], true);
        assert_eq!(report["platform"], std::env::consts::OS);
        assert_eq!(report["arch"], std::env::consts::ARCH);
        #[cfg(windows)]
        {
            // Report coordination support truthfully even if the package
            // happens to contain similarly named helper files.
            assert_eq!(report["hypervisor"], "Coordination only");
            for field in ["host_present", "vm_helper", "sandbox", "model_worker"] {
                assert_eq!(report[field], false, "unexpected capability {field}");
            }
        }
        assert!(!dir.path().join("profile").exists() && !dir.path().join("key").exists());
        let service = app(dir.path()).args(["serve", "--loopback"]).spawn()?;
        let mut s = Self { dir, service };
        s.wait_ready()?;
        Ok(s)
    }
    fn wait_ready(&mut self) -> Result<()> {
        let start = Instant::now();
        while kithrail_protocol::rpc(&self.dir.path().join("profile"), &json!({"op":"identity"}))
            .is_err()
        {
            ensure!(
                start.elapsed().as_secs() < 20 && self.service.try_wait()?.is_none(),
                "headless service unavailable"
            );
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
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
fn desktop_reconnect_preserves_offline_and_requires_manual_custom_restart() -> Result<()> {
    let mut node = Node::start()?;
    let initial = node.run(&["status"])?;
    assert_eq!(initial["loopback_only"], true);
    node.service.kill()?;
    node.service.wait()?;
    node.service = app(node.dir.path())
        .args(["serve", "--resume-network"])
        .stderr(Stdio::piped())
        .spawn()?;
    let started = Instant::now();
    while node.service.try_wait()?.is_none() {
        ensure!(
            started.elapsed().as_secs() < 20,
            "custom network unexpectedly restarted"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert!(!node.service.wait()?.success());
    let message = std::io::read_to_string(node.service.stderr.take().context("diagnostic")?)?;
    assert!(message.contains("original custom network settings"));

    // The owner can deliberately switch away from a previous custom mode.
    // A crash and subsequent desktop start must not undo the offline choice.
    for mode in ["--offline", "--resume-network"] {
        node.service = app(node.dir.path()).args(["serve", mode]).spawn()?;
        node.wait_ready()?;
        let current = node.run(&["status"])?;
        assert_eq!(current["device"], initial["device"]);
        assert_eq!(current["network"], false);
        assert_eq!(current["loopback_only"], false);
        node.service.kill()?;
        node.service.wait()?;
    }
    Ok(())
}

#[test]
fn native_daemon_supervises_only_the_reviewed_session_and_retires_the_folder_after_a_crash()
-> Result<()> {
    let mut node = Node::start()?;
    let profile = node.dir.path().join("profile");
    let project = node.run(&["create", "--name", "Scheduler exercise"])?;
    let project = project["project"].as_str().context("project")?;
    let key = kithrail_identity::Identity::generate().id();
    let mut pin = vec![
        "farm",
        "pin",
        "--project",
        project,
        "--signer",
        &key,
        "--mode",
        "personal",
        "--watch",
    ];
    assert!(node.run(&pin).is_err());
    let mut settings = node.run(&["settings"])?;
    let original = kithrail_protocol::rpc(&profile, &json!({"op":"status","project":project}))?;
    settings["projects"][project] = json!({"spec":original["view"]["spec"]});
    kithrail_protocol::rpc(&profile, &json!({"op":"configure","settings":settings}))?;
    assert!(node.run(&pin).is_err());
    settings["contribution"]["enabled"] = json!(true);
    kithrail_protocol::rpc(&profile, &json!({"op":"configure","settings":settings}))?;
    let preview = node.run(&pin)?;
    assert_eq!(preview["choice"]["watch"], true);
    assert!(preview["recipient"].is_null());
    let folder = profile.join(preview["inbox"].as_str().context("missing folder")?);
    assert!(!folder.try_exists()?);
    pin.extend([
        "--approve",
        preview["approval"].as_str().context("approval")?,
    ]);
    node.run(&pin)?;
    assert!(node.run(&pin).is_err());
    let inbox = ["farm", "inbox", "--project", project];
    let status = node.run(&inbox)?;
    assert_eq!(
        std::path::Path::new(status["inbox"].as_str().context("folder")?).canonicalize()?,
        folder.canonicalize()?
    );
    let stop = folder.join(format!("{}.stop", "3".repeat(64)));
    kithrail_store::save_private(&stop, &[][..])?;
    let health = folder.join("health.json");
    let wait = |check: &dyn Fn() -> bool| -> Result<()> {
        let start = Instant::now();
        while !check() {
            ensure!(
                start.elapsed() < Duration::from_secs(12),
                "supervised inbox timed out"
            );
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    };
    wait(&|| health.is_file() && !stop.exists())?;
    assert_eq!(node.run(&inbox)?["progress"]["stopped"], 1);
    assert_eq!(node.run(&["farm", "status"])?["active"], json!([]));
    let leftover = folder.join("owner.txt");
    std::fs::write(&leftover, b"preserve")?;
    node.service.kill()?;
    node.service.wait()?;
    node.service = app(node.dir.path()).args(["serve", "--loopback"]).spawn()?;
    wait(&|| {
        kithrail_protocol::rpc(&profile, &json!({"op":"identity"})).is_ok() && !health.exists()
    })?;
    assert_eq!(std::fs::read(&leftover)?, b"preserve");
    assert!(node.run(&inbox).is_err());
    assert!(node.run(&pin).is_err());
    assert_eq!(node.run(&["farm", "status"])?["grants"], json!([]));
    Ok(())
}

#[test]
fn farm_inbox_only_consumes_bounded_protocol_inputs_and_reports_local_health() -> Result<()> {
    let node = Node::start()?;
    let inbox = node.dir.path().join("inbox");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&inbox)?;
    }
    #[cfg(windows)]
    kithrail_windows::create_dir(&inbox)?;
    let path = inbox.to_str().unwrap();
    let command = ["farm", "watch", "--inbox", path, "--once"];
    let nonce = "1".repeat(64);
    let stop = inbox.join(format!("{nonce}.stop"));
    let offer = inbox.join(format!("{nonce}.lease.json"));
    let payload = json!({"value":{"version":1,"signer":"2".repeat(64),"device":"3".repeat(64),
        "project":"test","objective":"goal","agent":"4".repeat(64),"scope":"5".repeat(64),
        "kind":"review","mode":"volunteer","issued_at":1,"expires_at":60,"nonce":nonce},"signature":""});
    kithrail_store::save_private(&offer, serde_json::to_vec(&payload)?.as_slice())?;
    kithrail_store::save_private(&stop, &[][..])?;
    let unrelated = inbox.join("notes.txt");
    std::fs::write(&unrelated, b"unrelated")?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&unrelated, inbox.join(format!("{}.stop", "6".repeat(64))))?;
    }
    let first = node.run(&command)?;
    assert_eq!(first["stopped"], 1);
    assert_eq!(first["rejected"], 1);
    assert_eq!(first["accepted"], 0);
    assert!(!offer.exists() && !stop.exists());
    assert!(offer.with_extension("rejected").is_file());
    assert_eq!(std::fs::read(&unrelated)?, b"unrelated");
    let status = node.run(&["farm", "status"])?;
    assert_eq!(status["active"], json!([]));
    assert_eq!(status["grants"], json!([]));
    let health = inbox.join("health.json");
    let data: Value = serde_json::from_slice(&std::fs::read(&health)?)?;
    assert_eq!(data["enabled"], false);
    assert_eq!(data.as_object().unwrap().len(), 10);
    for field in [
        "sampled_at",
        "cpu_pct",
        "gpu_pct",
        "idle_secs",
        "free_mib",
        "on_ac",
        "hot",
        "memory_pressure",
        "thermal_pending",
    ] {
        assert!(data.get(field).is_some());
    }
    // Use the installed CLI path in both directions. Existing private files
    // must be replaceable when Linux consent changes without resuming work.
    let mut settings = node.run(&["settings"])?;
    settings["contribution"]["headless"] = json!(true);
    let enable = node.invoke(&["configure", "-"], Some(&settings));
    if cfg!(target_os = "linux") {
        enable?;
        let packet = node.run(&["farm", "health"])?;
        assert_eq!(packet["headless"], true);
        assert_eq!(packet["enabled"], false);
        assert_eq!(node.run(&command)?["stopped"], 0);
        let saved: Value = serde_json::from_slice(&std::fs::read(&health)?)?;
        assert_eq!(saved["headless"], true);
        assert_eq!(saved.as_object().unwrap().len(), 11);
        if std::env::var_os("XDG_SESSION_ID").is_none() {
            assert!(packet["idle_secs"].is_null());
            assert!(saved["idle_secs"].is_null());
        }
        settings["contribution"]["headless"] = json!(false);
        node.invoke(&["configure", "-"], Some(&settings))?;
    } else {
        assert!(enable.is_err());
    }
    assert_eq!(node.run(&["settings"])?["contribution"]["headless"], false);
    assert!(node.run(&["farm", "health"])?.get("headless").is_none());
    assert_eq!(node.run(&command)?["stopped"], 0);
    let reset: Value = serde_json::from_slice(&std::fs::read(&health)?)?;
    assert_eq!(reset.as_object().unwrap().len(), 10);
    assert!(reset.get("headless").is_none());
    std::fs::write(&health, b"unrelated")?;
    assert!(node.run(&command).is_err());
    assert_eq!(std::fs::read(&health)?, b"unrelated");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&inbox, std::fs::Permissions::from_mode(0o755))?;
        assert!(node.run(&command).is_err());
    }
    Ok(())
}

#[test]
fn reward_opt_in_is_local_revocable_and_does_not_grant_execution() -> Result<()> {
    let node = Node::start()?;
    let before = node.run(&["status"])?;
    assert_eq!(before["rewards"]["state"], "unanswered");
    let device = node.run(&["machine"])?;
    assert_eq!(device, before["machine"]);
    assert_eq!(
        device["name"].as_str().unwrap().split_whitespace().count(),
        4
    );
    assert_eq!(device["review_required"], false);
    assert!(!device.to_string().contains("_seal"));
    let expected = device["expected"].as_str().unwrap();
    assert!(node.run(&["machine", "--confirm", expected]).is_err());
    assert!(
        node.run(&["machine", "--track-volume", "true", "--expected", "bad"])
            .is_err()
    );
    assert_eq!(
        node.run(&["machine", "--track-volume", "false", "--expected", expected])?,
        device
    );
    let file = node.dir.path().join("request.json");
    let create = [
        "rewards",
        "challenge",
        "--chain-id",
        "82778318700545",
        "--address",
        "0x1212121212121212121212121212121212121212",
        "--output",
        file.to_str().unwrap(),
    ];
    assert!(node.run(&create).is_err() && !file.exists());
    node.run(&["rewards", "enable"])?;
    let mut missing = create;
    missing[7] = "absent/request.json";
    let failure = node.run(&missing).unwrap_err();
    assert!(failure.to_string().contains("No reward request was sent"));
    assert_eq!(node.run(&["rewards", "status"])?["state"], "enabled");
    let failure = node
        .run(&[
            "rewards",
            "registration",
            "--project",
            "test",
            "--agent",
            "device",
            "--output",
            "absent/registration.json",
        ])
        .unwrap_err();
    assert!(failure.to_string().contains("No reward request was sent"));
    node.run(&create)?;
    let signed: Value = serde_json::from_slice(&std::fs::read(&file)?)?;
    assert_eq!(signed["value"]["device"], before["device"]["id"]);
    assert_eq!(signed["value"]["chain_id"], 82778318700545_u64);
    assert!(node.run(&create).is_err());
    assert_eq!(node.run(&["rewards", "status"])?["state"], "pending");
    let response = node.dir.path().join("wrong.json");
    std::fs::write(&response, br#"{"wrong":"do not log untrusted bytes"}"#)?;
    let error = node
        .run(&["rewards", "pair", "--response", response.to_str().unwrap()])
        .unwrap_err();
    assert!(!error.to_string().contains("do not log"));
    node.run(&["rewards", "revoke"])?;
    node.run(&["rewards", "disable"])?;
    let after = node.run(&["status"])?;
    assert_eq!(after["rewards"]["state"], "disabled");
    assert_eq!(before["device"], after["device"]);
    assert_eq!(before["contribution"], after["contribution"]);
    assert_eq!(before["accounts"], after["accounts"]);
    assert_eq!(before["projects"], after["projects"]);
    assert!(
        after["jobs"].as_object().is_some_and(|v| v.is_empty())
            || after["jobs"].as_array().is_some_and(|v| v.is_empty())
    );
    Ok(())
}

#[test]
fn physical_limits_are_versioned_and_cannot_grant_contribution() -> Result<()> {
    let node = Node::start()?;
    let snapshot = node.run(&["status"])?;
    let first = node.run(&["resources"])?;
    assert_eq!(snapshot["physical_limits"], first);
    let revision = first["expected"].as_str().unwrap();
    assert!(
        node.run(&["resources", "--watts", "240", "--daily-wh", "1"])
            .is_err()
    );
    assert!(
        node.run(&[
            "resources",
            "--expected",
            revision,
            "--watts",
            "0",
            "--daily-wh",
            "1"
        ])
        .is_err()
    );
    let applied = node.run(&[
        "resources",
        "--expected",
        revision,
        "--watts",
        "240",
        "--daily-wh",
        "1",
        "--peer-mib-per-minute",
        "4",
    ])?;
    assert_eq!(
        applied["limits"]["power"],
        json!({"watts":240,"daily_wh":1})
    );
    assert!(
        node.run(&["resources", "--expected", revision, "--no-transfer-limit"])
            .is_err()
    );
    let changed = node.run(&[
        "resources",
        "--expected",
        applied["expected"].as_str().unwrap(),
        "--no-power-limit",
    ])?;
    assert_eq!(
        changed["limits"],
        json!({"power":null,"peer_mib_per_minute":4})
    );
    let current = node.run(&["status"])?;
    assert_eq!(current["contribution"], snapshot["contribution"]);
    assert_eq!(current["projects"], snapshot["projects"]);
    assert_eq!(current["physical_limits"], changed);
    Ok(())
}

#[test]
fn hosted_zero_slots_preserve_device_contribution_and_account_limits() -> Result<()> {
    let node = Node::start()?;
    let original = node.run(&["status"])?;
    let mut expected = original["contribution"].clone();
    for provider in ["codex", "claude", "cursor"] {
        expected["provider_slots"][provider] = json!(0);
    }
    let paused = node.run(&[
        "concurrency",
        "--codex",
        "0",
        "--claude",
        "0",
        "--cursor",
        "0",
    ])?;
    assert_eq!(paused["provider_slots"], expected["provider_slots"]);
    assert_eq!(node.run(&["concurrency"])?, paused);
    for (option, limit) in [("--total", "0"), ("--local", "0"), ("--cursor", "17")] {
        assert!(node.run(&["concurrency", option, limit]).is_err());
    }
    let snapshot = node.run(&["status"])?;
    assert_eq!(snapshot["contribution"], expected);
    assert_eq!(snapshot["accounts"], original["accounts"]);
    node.run(&["concurrency", "--codex", "1"])?;
    expected["provider_slots"]["codex"] = json!(1);
    assert_eq!(node.run(&["status"])?["contribution"], expected);
    Ok(())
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
    // A named catalog model needs its one-time allowance even when the
    // current device cannot fit any automatic recommendation.
    let settings = peer.run(&["settings"])?;
    assert_eq!(settings["automatic_models"], false);
    assert_eq!(settings["model_download_mib"], 0);
    let cache = peer.dir.path().join("profile").join("models");
    let unchanged = || -> Result<Value> {
        let current = peer.run(&["scope", p])?;
        assert_eq!(current["spec_hash"], hash);
        for flag in ["local_work_enabled", "enrolled", "validation"] {
            assert_eq!(current[flag], false);
        }
        assert_eq!(current["workers"], json!([]));
        assert_eq!(current["installed_models"], json!([]));
        ensure!(
            !cache.try_exists()? || cache.read_dir()?.next().is_none(),
            "unexpected model cache contents"
        );
        ensure!(peer.run(&["settings"])? == settings, "authority changed");
        Ok(current)
    };
    unchanged()?;
    let model = kithrail_inference::catalog()?
        .into_iter()
        .find(|m| m.name == "qwen3-0.6b-q8")
        .context("missing small catalog model")?;
    let needed = model.bytes.div_ceil(1 << 20);
    let failure = peer
        .run(&["enroll", p, "--spec", hash, "--worker", &model.name])
        .unwrap_err();
    ensure!(
        failure
            .to_string()
            .contains(&format!("one-time allowance of {needed} MiB")),
        "unexpected worker enrollment error {failure}"
    );
    // The team command sizes its own selection. Compare the refusal to
    // live status on either side of the command in case capacity changes.
    peer.wait_for_capacity(p)?;
    let before = unchanged()?;
    let failure = peer
        .run(&["enroll", p, "--spec", hash, "--team"])
        .unwrap_err()
        .to_string();
    let after = unchanged()?;
    let matches_plan = |scope: &Value| {
        let plan = &scope["local_team"];
        let Some(picks) = plan["picks"].as_array() else {
            return false;
        };
        if picks.is_empty() {
            plan["download_bytes"] == 0
                && plan["problem"].as_str().is_some_and(|problem| {
                    !problem.is_empty()
                        && failure
                            .lines()
                            .any(|line| line.strip_prefix("Error: ") == Some(problem))
                })
        } else {
            plan["problem"].is_null()
                && plan["download_bytes"]
                    .as_u64()
                    .is_some_and(|bytes| bytes > 0)
                && failure.contains("missing weights require a one-time allowance")
        }
    };
    ensure!(
        matches_plan(&before) || matches_plan(&after),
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
    unchanged()?;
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
