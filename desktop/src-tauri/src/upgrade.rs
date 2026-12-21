//! Opening a different bundle does not replace the daemon keeping the profile
//! open. Restart only on a deliberate request, with a second live status check.
use super::*;
use anyhow::{Context, Result, ensure};
use semver::Version;
use std::io::{Read, Write};

const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn version(dir: &Path, snapshot: &Value) -> Result<String> {
    if let Some(v) = snapshot["release"].as_str() {
        return Ok(v.to_owned());
    }
    // The first preview reported its release only in the lightweight doctor.
    rpc(dir, &json!({"op":"doctor"}))?["version"]
        .as_str()
        .map(str::to_owned)
        .context("cannot identify the running Kithrail release")
}

fn older(release: &str) -> bool {
    Version::parse(release).is_ok_and(|v| v < Version::parse(CURRENT).expect("package version"))
}

pub(super) fn annotate(dir: &Path, snapshot: &mut Value) -> Result<()> {
    let release = version(dir, snapshot)?;
    if release != CURRENT {
        snapshot["upgrade"] = json!({
            "running":release, "installed":CURRENT, "older":older(&release)
        });
    }
    Ok(())
}

fn allow(snapshot: &Value, device: &str, expected: &str, actual: &str, online: bool) -> Result<()> {
    ensure!(
        !device.is_empty()
            && snapshot["device"]["id"] == device
            && actual == expected
            && older(actual)
            && snapshot["network"] == online,
        "the running daemon or profile changed. Reconnect to check its status"
    );
    ensure!(
        snapshot["custom_network"] != true,
        "Restart this node with its existing network settings"
    );
    ensure!(
        snapshot["contribution"]["enabled"] == false
            && snapshot["jobs"].as_array().is_some_and(Vec::is_empty)
            && snapshot.get("installation").is_some_and(Value::is_null),
        "stop local work and wait for jobs and setup to finish first"
    );
    Ok(())
}

// The updated process opens its own credential store under its own signature.
// Nothing secret crosses the pipes. If the user declines the OS prompt or
// closes the dashboard, the original daemon still owns the profile.
struct Pending(Option<std::process::Child>);

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Pending {
    fn prepare(device: &str, online: bool) -> Result<Self> {
        let child = node_command(!online)?
            .args(["--handoff", device])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut pending = Self(Some(child));
        let mut pipe = pending
            .0
            .as_mut()
            .unwrap()
            .stdout
            .take()
            .context("node output unavailable")?;
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut data = [0; 6];
            let ok = pipe.read_exact(&mut data).is_ok() && &data == b"ready\n";
            let _ = send.send(ok);
        });
        ensure!(
            receive.recv_timeout(Duration::from_secs(180)) == Ok(true),
            "The updated node could not open this device’s key. The current node is still running. Unlock your credential store and try again."
        );
        Ok(pending)
    }

    fn activate(&mut self) -> Result<std::process::Child> {
        self.0
            .as_mut()
            .and_then(|child| child.stdin.take())
            .context("missing dashboard handoff")?
            .write_all(b"go\n")?;
        // The service now owns startup. Keep its handle only to distinguish a
        // failed migration from a slow one, never to terminate an active node.
        self.0.take().context("missing updated service")
    }
}

fn restart(device: String, expected: String, online: bool) -> Result<()> {
    let dir = home();
    let status = rpc(&dir, &json!({"op":"status"}))?;
    let actual = version(&dir, &status)?;
    allow(&status, &device, &expected, &actual, online)?;
    let lock_path = dir.join("daemon.lock");
    ensure!(
        lock_path.symlink_metadata()?.is_file(),
        "expected a profile lock"
    );
    let lock = std::fs::File::open(lock_path)?;
    let mut pending = Pending::prepare(&device, online)?;
    // Credentials may take time to approve. Recheck the running node and
    // work state before doing anything that interrupts service.
    let status = rpc(&dir, &json!({"op":"status"}))?;
    allow(
        &status,
        &device,
        &expected,
        &version(&dir, &status)?,
        online,
    )?;
    rpc(&dir, &json!({"op":"shutdown"}))?;
    let mut opening = None;
    let mut deadline = std::time::Instant::now() + Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        if opening.is_none() && !dir.join("control.sock").try_exists()? {
            // The server removes the socket before draining its background
            // tasks. Wait for the real profile lock before launching another.
            if lock.try_lock().is_err() {
                continue;
            }
            lock.unlock()?;
            // The standard service and the GUI both use the same profile
            // lock. A separately managed daemon may restart on its own.
            opening = Some(pending.activate()?);
            deadline = std::time::Instant::now() + PROFILE_OPEN_LIMIT;
        }
        if let Ok(now) = rpc(&dir, &json!({"op":"status"}))
            && now["release"] == CURRENT
        {
            ensure!(
                now["device"]["id"] == device
                    && now["network"] == online
                    && now["contribution"]["enabled"] == false,
                "reconnected to a different configuration. Inspect the running service"
            );
            return Ok(());
        }
        if let Some(child) = opening.as_mut()
            && child.try_wait()?.is_some()
        {
            anyhow::bail!(
                "The updated node exited during startup. Check available storage and the encrypted profile before retrying."
            )
        }
    }
    if opening.is_some() {
        anyhow::bail!(
            "The updated node is still opening the encrypted profile. Leave it running and reconnect after startup."
        )
    }
    anyhow::bail!("cannot reconnect to the updated node. Check the service or reopen the dashboard")
}

#[tauri::command]
pub(super) async fn restart_paused_node(
    device: String,
    expected: String,
    online: bool,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        restart(device, expected, online).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_are_explicit_and_only_for_the_same_stopped_node() {
        let paused = json!({"device":{"id":"local"},"contribution":{"enabled":false},
            "network":false,"installation":null,"jobs":[]});
        let check = |state: &Value| allow(state, "local", "0.1.0", "0.1.0", false);
        assert!(check(&paused).is_ok());
        for (key, value) in [
            ("jobs", json!([{}])),
            ("installation", json!({"kind":"cargo"})),
            ("network", json!(true)),
            ("custom_network", json!(true)),
            ("device", json!({"id":"other"})),
            ("contribution", json!({"enabled":true})),
            ("jobs", Value::Null),
        ] {
            let mut changed = paused.clone();
            changed[key] = value;
            assert!(check(&changed).is_err());
        }
        assert!(allow(&paused, "local", "0.1.0", CURRENT, false).is_err());
        for value in [CURRENT, "99.0.0", "unknown"] {
            assert!(allow(&paused, "local", value, value, false).is_err());
        }
    }

    #[test]
    #[ignore = "set KITHRAIL_OLD_DAEMON and KITHRAIL_NEW_DAEMON to trusted binaries"]
    fn switch_between_preview_versions() -> Result<()> {
        // Launch the production connector beside the new binary. Never change
        // this test runner's environment or open the interactive user's home.
        if std::env::var_os("KITHRAIL_UPGRADE_PROBE").is_none() {
            let scratch = tempfile::tempdir()?;
            let root = scratch.path().canonicalize()?;
            let probe = root.join("upgrade-probe");
            std::fs::copy(std::env::current_exe()?, &probe)?;
            std::fs::copy(
                std::env::var("KITHRAIL_NEW_DAEMON")?,
                root.join("kithraild"),
            )?;
            let result = Command::new(probe)
                .args([
                    "--ignored",
                    "--exact",
                    "upgrade::tests::switch_between_preview_versions",
                    "--nocapture",
                ])
                .current_dir(&root)
                .env_clear()
                .env(
                    "KITHRAIL_UPGRADE_PROBE",
                    std::env::var("KITHRAIL_OLD_DAEMON")?,
                )
                .env("KITHRAIL_HOME", root.join("node"))
                .env("KITHRAIL_KEY_FILE", root.join("key"))
                .env("HOME", &root)
                .env("TMPDIR", &root)
                .env("PATH", "/usr/bin:/bin")
                .status()?;
            ensure!(result.success(), "child upgrade test failed");
            return Ok(());
        }
        let root = std::env::current_dir()?;
        let dir = home();
        ensure!(
            dir == root.join("node")
                && std::env::current_exe()? == root.join("upgrade-probe")
                && std::env::var_os("KITHRAIL_KEY_FILE") == Some(root.join("key").into_os_string())
                && !dir.try_exists()?
                && !root.join("key").try_exists()?,
            "requires a fresh private profile"
        );
        let mut old = Command::new(std::env::var("KITHRAIL_UPGRADE_PROBE")?)
            .args(["serve", "--offline"])
            .stdin(Stdio::null())
            .spawn()?;
        let result = (|| -> Result<()> {
            for _ in 0..150 {
                if dir.join("control.sock").try_exists()? {
                    break;
                }
                ensure!(old.try_wait()?.is_none(), "old daemon exited early");
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut status = rpc(&dir, &json!({"op":"status"}))?;
            annotate(&dir, &mut status)?;
            let previous = status["upgrade"]["running"]
                .as_str()
                .context("expected an older binary")?
                .to_owned();
            let id = status["device"]["id"].as_str().unwrap().to_owned();
            status["contribution"]["enabled"] = json!(true);
            rpc(
                &dir,
                &json!({"op":"contribute","settings":status["contribution"]}),
            )?;
            ensure!(
                restart(id.clone(), previous.clone(), false).is_err() && old.try_wait()?.is_none(),
                "a node accepting contributions must not be restarted"
            );
            rpc(&dir, &json!({"op":"stop_local"}))?;
            // A missing credential must leave the old process and its open
            // store intact. This profile is generated for this test only.
            std::fs::rename(root.join("key"), root.join("offline-key"))?;
            ensure!(
                restart(id.clone(), previous.clone(), false).is_err()
                    && old.try_wait()?.is_none()
                    && rpc(&dir, &json!({"op":"status"}))?["device"]["id"] == id,
                "a failed credential check interrupted the old node"
            );
            std::fs::rename(root.join("offline-key"), root.join("key"))?;
            restart(id.clone(), previous.clone(), false)?;
            let after = rpc(&dir, &json!({"op":"status"}))?;
            ensure!(
                after["device"]["id"] == id
                    && after["release"] == CURRENT
                    && after["network"] == false
                    && after["contribution"]["enabled"] == false,
                "device identity or offline mode changed during restart"
            );
            println!("Reopened {previous} on {CURRENT} with the same paused, offline identity");
            Ok(())
        })();
        let _ = rpc(&dir, &json!({"op":"shutdown"}));
        for _ in 0..150 {
            if old.try_wait()?.is_some() && !dir.join("control.sock").try_exists()? {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if old.try_wait()?.is_none() {
            let _ = old.kill();
        }
        old.wait()?;
        result?;
        ensure!(
            !dir.join("control.sock").try_exists()?,
            "test daemon did not stop"
        );
        Ok(())
    }

    #[test]
    fn same_release_requires_no_extra_inspection() -> Result<()> {
        let mut status = json!({"release":CURRENT});
        annotate(Path::new("/unavailable"), &mut status)?;
        assert!(status.get("upgrade").is_none());
        status["release"] = json!("0.1.0");
        annotate(Path::new("/unavailable"), &mut status)?;
        assert_eq!(status["upgrade"]["older"], true);
        Ok(())
    }
}
