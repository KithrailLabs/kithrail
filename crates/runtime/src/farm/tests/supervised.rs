use super::*;
use std::{fs, io::Write};

fn send(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)?
    };
    #[cfg(windows)]
    let mut file = kithrail_windows::create_file(path)?;
    file.write_all(bytes)?;
    Ok(())
}

fn start(case: &Example, key: &Identity) -> Result<PathBuf> {
    start_public(case, &key.id())
}

pub(super) fn start_public(case: &Example, signer: &str) -> Result<PathBuf> {
    case.rt.farm_request(Request::Revoke {
        project: case.project.clone(),
    })?;
    let choice = Choice {
        project: case.project.clone(),
        signer: signer.into(),
        mode: case.mode,
        hours: 1,
        watch: true,
    };
    let pin = |watch, approval| {
        case.rt.farm_request(Request::Pin {
            choice: Choice {
                watch,
                ..choice.clone()
            },
            approval,
        })
    };
    // An ordinary grant approval cannot create a watcher.
    let plain = pin(false, None)?;
    assert!(pin(true, Some(plain["approval"].as_str().unwrap().into())).is_err());
    let preview = pin(true, None)?;
    let path = case.rt.home.join(preview["inbox"].as_str().unwrap());
    assert!(!path.try_exists()?);
    let status = pin(true, Some(preview["approval"].as_str().unwrap().into()))?;
    assert_eq!(status["grants"][0]["inbox"]["folder"], preview["inbox"]);
    files::directory(&path)?;
    Ok(path)
}

#[test]
fn external_scheduler_fixture_routes_the_original_acknowledgements_through_the_inbox() -> Result<()>
{
    for mode in [Mode::Reward, Mode::Funded] {
        let scheduler = Identity::generate();
        let case = Example::mode(&scheduler.id(), mode)?;
        let dir = start(&case, &scheduler)?;
        let lease = case.lease(&scheduler, 60)?;
        let result = case.exercise(&lease, None, Some(&dir))?;
        assert_eq!(result["accepted"]["id"], lease.value.nonce);
        assert_eq!(result["stopped"]["state"], "stopped");
        assert_eq!(result["replay_rejected"], true);
    }
    Ok(())
}

pub(super) fn deliver(case: &Example, dir: &Path, name: &str, bytes: &[u8]) -> Result<Value> {
    let folder = dir.file_name().unwrap().to_str().unwrap();
    assert_eq!(dir, case.rt.home.join(folder));
    let path = dir.join(name);
    send(&path, bytes)?;
    let mut response = None;
    let result = files::supervised(dir, &mut |request| {
        let sampled = matches!(request, Request::Health);
        let value = case
            .rt
            .farm_exchange(request, Some((&case.project, folder)))?;
        if !sampled {
            assert!(response.replace(value.clone()).is_none());
        }
        Ok(value)
    })?;
    ensure!(
        result["rejected"] == 0 && !path.try_exists()? && dir.join("health.json").is_file(),
        "the monitored private inbox did not consume its authorized message"
    );
    response.context("no daemon acknowledgement")
}

#[test]
fn private_inbox_accepts_one_signed_permit_then_preserves_its_hold_after_stopping() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Volunteer)?;
    let dir = start(&case, &scheduler)?;
    let lease = case.lease(&scheduler, 60)?;
    let name = dir.join(format!("{}.lease.json", lease.value.nonce));
    send(&name, &serde_json::to_vec(&lease)?)?;
    case.rt.poll_inboxes()?;
    assert!(!name.try_exists()?);
    let status = case.rt.farm_request(Request::Status)?;
    assert_eq!(status["active"][0]["id"], lease.value.nonce);
    assert_eq!(status["grants"][0]["inbox"]["accepted"], 1);
    assert!(
        status["grants"][0]["inbox"]["checked_at"]
            .as_u64()
            .is_some_and(|t| t > 0)
    );
    assert!(dir.join("health.json").is_file());
    let job = case.job();
    case.rt
        .state
        .lock()
        .jobs
        .insert(job.key.clone(), job.clone());
    send(&dir.join(format!("{}.stop", lease.value.nonce)), b"")?;
    case.rt.poll_inboxes()?;
    assert!(job.token.is_cancelled());
    let status = case.rt.farm_request(Request::Status)?;
    assert_eq!(status["grants"][0]["inbox"]["stopped"], 1);
    assert!(status["holds"][0]["expected"].is_string());
    case.rt.farm_request(Request::Revoke {
        project: case.project.clone(),
    })?;
    case.rt.poll_inboxes()?;
    assert!(!dir.try_exists()?);
    Ok(())
}

#[test]
fn crash_recovery_never_adopts_leftover_messages_or_watcher_authority() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Personal)?;
    let first = start(&case, &scheduler)?;
    case.rt.poll_inboxes()?;
    let lease = case.lease(&scheduler, 60)?;
    let pending = first.join(format!("{}.lease.json", lease.value.nonce));
    let message = serde_json::to_vec(&lease)?;
    send(&pending, &message)?;
    case.rt.state.lock().farm = Queue::load(&case.rt.db)?;
    case.rt.poll_inboxes()?;
    assert!(case.inspect().is_err());
    assert!(!first.join("health.json").try_exists()?);
    assert_eq!(fs::read(&pending)?, message);
    let second = start(&case, &scheduler)?;
    assert_ne!(first, second);
    case.rt.poll_inboxes()?;
    assert_eq!(case.rt.farm_request(Request::Status)?["active"], json!([]));
    assert!(case.submit(&lease).is_err());
    assert_eq!(fs::read(pending)?, message);
    Ok(())
}

#[test]
fn a_project_stop_precedes_delivery_and_cannot_preempt_another_project() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Funded)?;
    let dir = start(&case, &scheduler)?;
    let lease = case.lease(&scheduler, 60)?;
    let id = &lease.value.nonce;
    let path = dir.join(format!("{id}.lease.json"));
    send(&path, &serde_json::to_vec(&lease)?)?;
    send(&dir.join(format!("{id}.stop")), b"")?;
    case.rt.poll_inboxes()?;
    let status = case.rt.farm_request(Request::Status)?;
    assert_eq!(status["grants"][0]["inbox"]["stopped"], 1);
    assert_eq!(status["grants"][0]["inbox"]["rejected"], 1);
    assert_eq!(status["active"], json!([]));
    assert_eq!(status["holds"], json!([]));
    assert!(path.with_extension("rejected").is_file());
    let restored = Queue::load(&case.rt.db)?;
    assert!(
        restored
            .conditions
            .used
            .contains_key(&pending_stop(&case.project, id))
    );
    assert!(!restored.conditions.used.contains_key(id));
    assert!(
        !restored
            .conditions
            .used
            .contains_key(&pending_stop("elsewhere", id))
    );
    assert!(case.submit(&lease).is_err());
    Ok(())
}

#[test]
fn malformed_input_cancels_active_work_retains_the_hold_and_preserves_files() -> Result<()> {
    for why in [
        "bad_lease",
        "bad_stop",
        "unrelated_health",
        "duplicate_refusal",
    ] {
        let scheduler = Identity::generate();
        let case = Example::mode(&scheduler.id(), Mode::Funded)?;
        let dir = start(&case, &scheduler)?;
        let lease = case.lease(&scheduler, 60)?;
        let path = dir.join(format!("{}.lease.json", lease.value.nonce));
        case.submit(&lease)?;
        let job = case.job();
        case.rt
            .state
            .lock()
            .jobs
            .insert(job.key.clone(), job.clone());
        let data = match why {
            "bad_lease" => (path, b"invalid".as_slice()),
            "bad_stop" => {
                send(&path, &serde_json::to_vec(&lease)?)?;
                (
                    dir.join(format!("{}.stop", lease.value.nonce)),
                    b"cancel".as_slice(),
                )
            }
            "unrelated_health" => (
                dir.join("health.json"),
                br#"{"sampled_at":1,"enabled":true,"comment":"mine"}"#.as_slice(),
            ),
            _ => {
                send(&path, &serde_json::to_vec(&lease)?)?;
                (path.with_extension("rejected"), b"preserve".as_slice())
            }
        };
        send(&data.0, data.1)?;
        case.rt.poll_inboxes()?;
        assert!(job.token.is_cancelled(), "{why}");
        assert_eq!(fs::read(&data.0)?, data.1, "{why}");
        let status = case.rt.farm_request(Request::Status)?;
        assert_eq!(status["active"], json!([]), "{why}");
        assert_eq!(status["grants"], json!([]), "{why}");
        assert_eq!(status["holds"][0]["mode"], "funded", "{why}");
    }
    Ok(())
}

#[test]
fn neither_watcher_mode_can_step_over_a_broken_cancellation() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Reward)?;
    let dir = start(&case, &scheduler)?;
    let lease = case.lease(&scheduler, 60)?;
    let id = &lease.value.nonce;
    let path = dir.join(format!("{id}.lease.json"));
    send(&path, &serde_json::to_vec(&lease)?)?;
    send(&dir.join(format!("{id}.stop")), b"not empty")?;
    let summary = files::poll(&dir, &mut |request| case.rt.farm_request(request))?;
    assert_eq!(summary["accepted"], 0);
    assert_eq!(summary["rejected"], 2);
    case.rt.poll_inboxes()?;
    let status = case.rt.farm_request(Request::Status)?;
    assert_eq!(status["active"], json!([]));
    assert_eq!(status["holds"], json!([]));
    assert_eq!(status["grants"], json!([]));
    assert!(path.is_file());
    Ok(())
}

#[test]
fn shutdown_pause_expiry_and_wallet_withdrawal_close_supervised_work() -> Result<()> {
    for why in ["pause", "shutdown", "expiry", "wallet", "withdraw"] {
        let scheduler = Identity::generate();
        let case = Example::mode(&scheduler.id(), Mode::Funded)?;
        let dir = start(&case, &scheduler)?;
        let lease = case.lease(&scheduler, 60)?;
        case.submit(&lease)?;
        let job = case.job();
        case.rt
            .state
            .lock()
            .jobs
            .insert(job.key.clone(), job.clone());
        match why {
            "pause" => {
                case.rt
                    .db
                    .append(&case.project, Action::Pause { paused: true })?;
            }
            "shutdown" => case.rt.stop.cancel(),
            "withdraw" => {
                case.rt.rewards(RewardRequest::Withdraw {
                    project: case.project.clone(),
                    agent: case.agent.clone(),
                })?;
                case.rt.rewards(RewardRequest::Registration {
                    project: case.project.clone(),
                    agent: case.agent.clone(),
                })?;
            }
            "expiry" => {
                case.rt
                    .state
                    .lock()
                    .farm
                    .grants
                    .get_mut(&case.project)
                    .unwrap()
                    .deadline = Instant::now()
            }
            _ => {
                case.rt.rewards(RewardRequest::Disable)?;
            }
        }
        case.rt.poll_inboxes()?;
        assert!(job.token.is_cancelled(), "{why}");
        assert!(!dir.try_exists()?, "{why}");
        let status = case.rt.farm_request(Request::Status)?;
        assert_eq!(status["holds"][0]["mode"], "funded", "{why}");
        assert_eq!(status["grants"], json!([]), "{why}");
        assert!(case.submit(&lease).is_err());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn replacing_the_directory_with_a_link_stops_without_touching_its_target() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Personal)?;
    let dir = start(&case, &scheduler)?;
    fs::remove_dir(&dir)?;
    let other = tempfile::tempdir()?;
    let unrelated = other.path().join("health.json");
    fs::write(&unrelated, b"owner file")?;
    std::os::unix::fs::symlink(other.path(), &dir)?;
    case.rt.poll_inboxes()?;
    assert_eq!(fs::read(&unrelated)?, b"owner file");
    assert!(dir.is_symlink());
    assert!(case.inspect().is_err());
    Ok(())
}
