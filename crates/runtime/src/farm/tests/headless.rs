use super::*;

// The paired fixture uses the real sessionless Linux reading with synthetic
// hardware capacity. A later sample of zero simulates a returning user.
pub(super) fn sessionless() -> Result<Health> {
    ensure!(
        cfg!(target_os = "linux") && std::env::var_os("XDG_SESSION_ID").is_none(),
        "expected a sessionless Linux fixture"
    );
    let mut sample = health();
    sample.idle_secs = kithrail_inference::inactivity();
    ensure!(sample.idle_secs.is_none(), "unexpected idle source");
    Ok(sample)
}

pub(super) fn export(case: &Example, inbox: Option<&Path>, dir: &Path, active: bool) -> Result<()> {
    let path = inbox
        .context("expected supervised inbox")?
        .join("health.json");
    let mut sample = sessionless()?;
    if active {
        sample.idle_secs = Some(0);
    }
    let idle = sample.idle_secs;
    case.rt.pressure(sample);
    case.rt.poll_inboxes()?;
    files::require_health(&path)?;
    let bytes = files::read_private(&path)?;
    let packet: files::Health = serde_json::from_slice(&bytes)?;
    ensure!(
        packet.enabled && packet.headless && packet.idle_secs == idle,
        "unexpected private fixture health"
    );
    let name = if active {
        "activity.json"
    } else {
        "health.json"
    };
    kithrail_store::save_private(&dir.join(name), bytes.as_slice())?;
    Ok(())
}

#[test]
fn missing_inactivity_and_while_active_never_imply_headless_consent() -> Result<()> {
    let case = Example::mode(&Identity::generate().id(), Mode::Volunteer)?;
    let rt = &case.rt;
    let mut sample = health();
    sample.idle_secs = None;
    rt.pressure(sample.clone());
    let legacy = rt.farm_request(Request::Health)?;
    assert_eq!(legacy.as_object().unwrap().len(), 10);
    assert!(legacy.get("headless").is_none());
    assert!(legacy["idle_secs"].is_null());
    assert_eq!(legacy["enabled"], false);
    let decoded: files::Health = serde_json::from_value(legacy.clone())?;
    assert!(!decoded.headless);
    assert_eq!(serde_json::to_value(decoded)?, legacy);

    let mut limits = rt.settings().contribution;
    limits.idle_seconds = 0;
    rt.contribution(limits, None, None)?;
    rt.pressure(sample);
    let active = rt.farm_request(Request::Health)?;
    assert_eq!(active["enabled"], true);
    assert!(active["idle_secs"].is_null());
    assert!(active.get("headless").is_none());
    assert_eq!(rt.reward_status()?["state"], "unanswered");
    case.inspect()?;
    Ok(())
}

#[test]
fn headless_changes_retire_grants_and_previews_but_preserve_paid_holds() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Funded)?;
    let rt = &case.rt;
    let pending = case.lease(&scheduler, 120)?;
    let lease = case.lease(&scheduler, 120)?;
    case.submit(&lease)?;
    let job = case.job();
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    let prior = Queue::load(&rt.db)?.conditions;
    assert!(prior.used.contains_key(&lease.value.nonce));
    let mut limits = rt.settings().contribution;
    limits.headless = true;
    let result = rt.contribution(limits, None, None);
    if !cfg!(target_os = "linux") {
        assert!(result.is_err());
        assert!(!job.token.is_cancelled());
        assert!(!rt.settings().contribution.headless);
        assert_eq!(
            rt.farm_request(Request::Status)?["active"][0]["id"],
            lease.value.nonce
        );
        return Ok(());
    }
    result?;
    assert!(job.token.is_cancelled());
    rt.state.lock().jobs.clear();
    assert!(
        rt.db
            .local::<Settings>("settings")?
            .unwrap()
            .contribution
            .headless
    );
    let stopped = rt.farm_request(Request::Status)?;
    assert_eq!(stopped["active"], json!([]));
    assert_eq!(stopped["grants"], json!([]));
    assert_eq!(stopped["holds"][0]["mode"], "funded");
    assert!(stopped["holds"][0]["expected"].is_string());
    let restored = Queue::load(&rt.db)?;
    assert!(!restored.accepts(&case.view, &job));
    assert_eq!(
        serde_json::to_value(restored.conditions)?,
        serde_json::to_value(prior)?
    );
    assert!(case.inspect().is_err());

    // Even a setting restored before the next poll invalidates a pending decision.
    let pin = |approval| {
        rt.farm_request(Request::Pin {
            choice: Choice {
                project: case.project.clone(),
                signer: scheduler.id(),
                mode: case.mode,
                hours: 1,
                watch: true,
            },
            approval,
        })
    };
    let preview = pin(None)?;
    let approval = preview["approval"].as_str().context("preview")?;
    let configure = |headless| {
        let mut settings = rt.settings();
        settings.contribution.headless = headless;
        rt.configure(settings)
    };
    configure(false)?;
    configure(true)?;
    assert!(pin(Some(approval.into())).is_err());
    let inbox = supervised::start_public(&case, &scheduler.id())?;
    let mut sample = health();
    sample.idle_secs = None;
    sample.on_ac = Some(false);
    rt.pressure(sample.clone());
    assert_eq!(rt.farm_request(Request::Health)?["enabled"], false);
    assert!(case.inspect().is_err());
    sample.on_ac = Some(true);
    rt.pressure(sample.clone());
    rt.poll_inboxes()?;
    let path = inbox.join("health.json");
    files::require_health(&path)?;
    let packet: Value = serde_json::from_slice(&files::read_private(&path)?)?;
    assert_eq!(packet["enabled"], true);
    assert_eq!(packet["headless"], true);
    assert!(packet["idle_secs"].is_null());
    assert_ne!(case.inspect()?["scope"], pending.value.scope);
    assert!(case.submit(&pending).is_err());
    assert!(case.submit(&lease).is_err());
    case.submit(&case.lease(&scheduler, 120)?)?;
    sample.idle_secs = Some(0);
    rt.pressure(sample);
    assert_eq!(rt.farm_request(Request::Health)?["idle_secs"], 0);

    configure(false)?;
    assert!(
        !rt.db
            .local::<Settings>("settings")?
            .unwrap()
            .contribution
            .headless
    );
    rt.poll_inboxes()?;
    assert!(!inbox.try_exists()?);
    let final_state = rt.farm_request(Request::Status)?;
    assert_eq!(final_state["grants"], json!([]));
    assert_eq!(final_state["active"], json!([]));
    assert_eq!(final_state["holds"][0]["mode"], "funded");
    assert!(!Queue::load(&rt.db)?.accepts(&case.view, &job));
    Ok(())
}
