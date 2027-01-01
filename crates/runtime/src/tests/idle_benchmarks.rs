use super::*;

fn healthy(rt: &Runtime) {
    rt.state.lock().health = Health {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cores: 4,
        total_mib: 16000,
        free_mib: 10000,
        on_ac: Some(true),
        idle_secs: Some(900),
        ..Default::default()
    };
}
fn setup(root: &Path, skills: &[&str], second: bool) -> Result<(Arc<Runtime>, Id, Id)> {
    let db = Store::open(root.join("db"), Identity::generate())?;
    let project_id = db.create(project())?;
    let rt = Runtime::new(db.clone(), root.into(), None)?;
    let mut binding = local(&project_id, skills);
    let assignment = Assignment::new(db.view(&project_id)?.spec);
    coverage::register(&db, &project_id, &assignment, &binding)?;
    let mut settings = Settings {
        contribution: Contribution {
            idle_seconds: 600,
            allow_battery: false,
            ..enabled()
        },
        projects: Map::from([(project_id.clone(), assignment)]),
        ..Default::default()
    };
    let mut other = String::new();
    if second {
        other = db.create(project())?;
        binding.projects.insert(other.clone());
        settings
            .projects
            .insert(other.clone(), Assignment::new(db.view(&other)?.spec));
    }
    settings.bindings.insert(binding.id.clone(), binding);
    rt.configure(settings)?;
    healthy(&rt);
    Ok((rt, project_id, other))
}

fn limit(rt: &Runtime, n: u8) -> Result<()> {
    let mut rules = rt.settings().contribution;
    rules.idle_benchmarks = n;
    rt.contribution(rules, None, Some(rt.settings().limits_hash()))
}

// These admission checks never yield to the spawned worker. No real model
// or environment is required for the ordinary suite.
#[tokio::test]
async fn only_spare_time_can_start_a_granted_test_and_lowering_the_limit_stops_it() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, p, _) = setup(root.path(), &["classify"], false)?;
    let before = rt.db.record_ids(&p)?;
    assert_eq!(rt.settings().contribution.idle_benchmarks, 0);
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    assert!(limit(&rt, 25).is_err());
    limit(&rt, 1)?;
    for change in 0..5 {
        healthy(&rt);
        let mut state = rt.state.lock();
        match change {
            0 => state.health.on_ac = Some(false),
            1 => state.health.idle_secs = Some(12),
            2 => state.health.hot = true,
            3 => state.health.thermal_pending = true,
            _ => state.health.free_mib = 20,
        }
        drop(state);
        rt.dispatch()?;
        assert!(rt.state.lock().jobs.is_empty());
    }
    assert_eq!(rt.idle_test_status(1, now())?["starts"], 0);
    healthy(&rt);
    rt.dispatch()?;
    let job = rt.state.lock().jobs.values().next().unwrap().clone();
    assert!(matches!(
        job.op,
        Operation::Benchmark {
            review: false,
            automatic: true
        }
    ));
    assert!(job.local() && !job.token.is_cancelled());
    let dashboard = rt.dashboard(Some(&p))?;
    assert_eq!(dashboard["idle_test_status"]["starts"], 1);
    assert!(dashboard["idle_test_status"]["next_slot"].is_u64());
    limit(&rt, 0)?;
    assert!(job.token.is_cancelled());
    rt.stop.cancel();
    assert_eq!(before, rt.db.record_ids(&p)?);
    assert!(rt.db.allowances()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn losing_thermal_readings_interrupts_a_running_idle_test_without_a_refund() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, _, _) = setup(root.path(), &["classify"], false)?;
    limit(&rt, 2)?;
    rt.dispatch()?;
    let job = rt.state.lock().jobs.values().next().unwrap().clone();
    let mut sample = rt.state.lock().health.clone();
    let memory = sample.total_mib;
    assert!(memory > 0 && !job.token.is_cancelled());
    sample.thermal_pending = true;
    rt.pressure(sample);
    assert!(job.token.is_cancelled());
    assert_eq!(rt.state.lock().health.total_mib, memory);
    assert_eq!(rt.idle_test_status(2, now())?["starts"], 1);
    rt.stop.cancel();
    Ok(())
}

#[tokio::test]
async fn newly_ready_work_preempts_an_idle_test_in_the_only_slot() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, p, other) = setup(root.path(), &["review", "implement"], true)?;
    let delay = format!("{other}/connect/local");
    rt.state.lock().retry.insert(delay.clone(), now() + 900);
    limit(&rt, 2)?;
    rt.dispatch()?;
    let job = rt.state.lock().jobs.values().next().unwrap().clone();
    assert_eq!(job.project, p);
    assert!(matches!(
        job.op,
        Operation::Benchmark {
            review: true,
            automatic: true
        }
    ));
    rt.dispatch()?;
    assert!(!job.token.is_cancelled());
    {
        let mut state = rt.state.lock();
        state.retry.remove(&delay);
        // The idle worker is already resident. The next job fits only
        // after the worker unloads and a new resource reading arrives.
        state.health.free_mib = 64;
    }
    rt.dispatch()?;
    assert!(job.token.is_cancelled());
    assert_eq!(
        rt.state.lock().jobs.len(),
        1,
        "wait for the worker to unload"
    );
    assert_eq!(rt.idle_test_status(2, now())?["starts"], 1);
    rt.stop.cancel();
    Ok(())
}

#[tokio::test]
async fn model_comparisons_yield_only_when_unloading_can_make_room() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, p, other) = setup(root.path(), &["review", "implement"], true)?;
    let need = workflow::model_memory(&rt.settings().bindings["local"]);
    assert!(need > 64 && need < 10000);
    let token = CancellationToken::new();
    let trial = rt.reserve_trial(&p, &token)?;
    // A small challenger cannot make enough room for the other project's
    // connection. Neither its download nor its test should be interrupted.
    trial.trial("downloading", "challenger.gguf", 1024);
    rt.state.lock().health.free_mib = 32;
    rt.dispatch()?;
    assert!(!token.is_cancelled());
    healthy(&rt);
    trial.trial_test("challenger", 32);
    rt.state.lock().health.free_mib = 32;
    rt.dispatch()?;
    assert!(!token.is_cancelled());
    // Now the waiting connection fits exactly after the trial unloads.
    rt.state.lock().health.free_mib = need - 32;
    rt.dispatch()?;
    assert!(token.is_cancelled());
    assert!(rt.state.lock().jobs.is_empty());
    drop(trial);
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    healthy(&rt);
    rt.dispatch()?;
    let job = rt.state.lock().jobs.values().next().unwrap().clone();
    assert_eq!(job.project, other);
    assert!(matches!(job.op, Operation::Connect));
    rt.stop.cancel();
    Ok(())
}

#[tokio::test]
async fn pause_and_license_withdrawal_prevent_even_synthetic_tests() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, p, _) = setup(root.path(), &["review"], false)?;
    limit(&rt, 4)?;
    rt.db.append(&p, Action::Pause { paused: true })?;
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    rt.db.append(&p, Action::Pause { paused: false })?;
    rt.set_licenses(
        None,
        rt.settings().license_revision(),
        ModelLicenses([ModelLicense::Mit].into()),
    )
    .await?;
    healthy(&rt);
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    assert_eq!(rt.idle_test_status(4, now())?["starts"], 0);
    Ok(())
}

#[tokio::test]
async fn changing_full_focus_cancels_an_idle_test_outside_the_selected_project() -> Result<()> {
    use kithrail_scheduler::focus::Mode;
    let root = tempfile::tempdir()?;
    let (rt, p, other) = setup(root.path(), &["classify"], true)?;
    let settings = rt.settings();
    coverage::register(
        &rt.db,
        &other,
        &settings.projects[&other],
        &settings.bindings["local"],
    )?;
    limit(&rt, 2)?;
    let choose = |project: Id| {
        let mut policy = rt.state.lock().focus.policy.clone();
        let revision = policy.revision();
        policy.projects = Mode::Full { project };
        rt.set_focus(revision, policy)
    };
    choose(p.clone())?;
    rt.dispatch()?;
    let job = rt.state.lock().jobs.values().next().unwrap().clone();
    assert_eq!(job.project, p);
    choose(other)?;
    assert!(job.token.is_cancelled());
    rt.stop.cancel();
    Ok(())
}

#[tokio::test]
async fn cancelled_test_is_charged_once_across_restarts_and_projects() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, p, other) = setup(root.path(), &["implement"], true)?;
    let s = rt.settings();
    coverage::register(&rt.db, &other, &s.projects[&other], &s.bindings["local"])?;
    limit(&rt, 2)?;
    rt.dispatch()?;
    let job = rt.state.lock().jobs.values().next().unwrap().clone();
    assert!(matches!(
        job.op,
        Operation::BenchmarkEdits { automatic: true }
    ));
    rt.stop.cancel();
    let next = Runtime::new(rt.db.clone(), root.path().into(), None)?;
    healthy(&next);
    next.dispatch()?;
    let second = next.state.lock().jobs.values().next().unwrap().clone();
    assert!(matches!(
        second.op,
        Operation::Benchmark {
            review: false,
            automatic: true
        }
    ));
    next.stop.cancel();
    let again = Runtime::new(rt.db.clone(), root.path().into(), None)?;
    healthy(&again);
    again.dispatch()?;
    assert!(again.state.lock().jobs.is_empty());
    assert_eq!(again.dashboard(Some(&p))?["idle_test_status"]["starts"], 2);
    assert_eq!(
        again.idle_test_status(2, now().saturating_sub(3600))?["starts"],
        2
    );
    assert_eq!(again.idle_test_status(2, now() + 86400)?["starts"], 0);
    again.stop.cancel();
    Ok(())
}

#[tokio::test]
#[ignore = "needs a signed local CPU worker and verified weights"]
async fn actual_missing_scores_use_one_local_test_and_survive_a_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, p, _) = setup(root.path(), &["classify"], false)?;
    let before = rt.db.record_ids(&p)?;
    limit(&rt, 2)?;
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.values().any(|j| j.op.idle_benchmark()));
    tokio::time::timeout(Duration::from_secs(240), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    let first = rt.dashboard(Some(&p))?;
    let receipt = &first["bindings"][0]["benchmark"];
    assert!(receipt["generated"].as_u64().is_some_and(|n| n > 0));
    println!(
        "Finished automatic general test with {} generated tokens",
        receipt["generated"]
    );
    rt.stop.cancel();
    let next = Runtime::new(rt.db.clone(), root.path().into(), None)?;
    healthy(&next);
    // Expire yesterday's allowance. The same valid evidence must still
    // suppress unnecessary retesting even when all slots are available.
    next.db.remove_local("idle-benchmarks/v1")?;
    next.dispatch()?;
    assert!(next.state.lock().jobs.is_empty());
    let status = next.dashboard(Some(&p))?;
    assert_eq!(&status["bindings"][0]["benchmark"], receipt);
    assert_eq!(status["idle_test_status"]["starts"], 0);
    assert_eq!(before, next.db.record_ids(&p)?);
    assert!(next.db.allowances()?.is_empty());
    next.stop.cancel();
    Ok(())
}
