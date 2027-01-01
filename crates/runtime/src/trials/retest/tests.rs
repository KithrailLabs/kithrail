use super::super::tests::trial_node;
use super::*;
use probes::ProbeResult::{Miss, Pass, UnsafeApproval};

#[tokio::test]
async fn local_review_requirement_preserves_implementation_and_stops_only_unscreened_reviews()
-> Result<()> {
    let (_home, rt, p) = trial_node()?;
    let mut s = rt.settings();
    let b = s.bindings.get_mut("local").unwrap();
    b.skills.extend(["review".into(), "implement".into()]);
    rt.configure(s)?;
    let s = rt.settings();
    let b = &s.bindings["local"];
    let v = rt.access(&p)?;
    let agent = workflow::identity(&rt.db.identity().id(), b);
    let initial = status(&rt, &p)?;
    assert_eq!(initial["require_review_test"], false);
    assert_eq!(initial["models"][0]["review_granted"], true);
    assert_eq!(initial["models"][0]["review_permitted"], true);
    assert_eq!(initial["models"][0]["implementation_granted"], true);
    assert_eq!(initial["models"][0]["review"]["qualified"], false);
    rt.check_review_dispatch(&v, b, s.max_tokens)?;

    let review_job = Job {
        key: "review".into(),
        project: p.clone(),
        agent: Some(agent.clone()),
        task: Some("task".into()),
        spec: digest(&v.spec),
        epoch: v.epoch,
        start: now(),
        op: Operation::Review {
            candidate: "candidate".into(),
        },
        token: CancellationToken::new(),
        provider: None,
    };
    let implement = Job {
        key: "write".into(),
        op: Operation::Implement {
            attempt: "attempt".into(),
            score: 1000,
        },
        token: CancellationToken::new(),
        ..review_job.clone()
    };
    for job in [review_job.clone(), implement.clone()] {
        rt.state.lock().jobs.insert(job.key.clone(), job);
    }
    let blocked = request(&rt, &p, Action::RequireReviewTest { required: true })?;
    assert_eq!(blocked["models"][0]["review_permitted"], false);
    assert_eq!(blocked["models"][0]["implementation_granted"], true);
    assert!(review_job.token.is_cancelled());
    assert!(!implement.token.is_cancelled());
    rt.state.lock().jobs.clear();
    assert!(rt.check_review_dispatch(&v, b, s.max_tokens).is_err());
    assert!(rt.review_restrictions(&v, &s).reason(&agent).is_some());
    let other = rt.db.create(crate::tests::project())?;
    assert!(!rt.review_requirement(&other)?.required);
    assert!(
        rt.change_retest(
            &p,
            initial["expected"].as_str().unwrap(),
            LocalRetest(Action::RequireReviewTest { required: false })
        )
        .is_err()
    );
    let released = request(&rt, &p, Action::RequireReviewTest { required: false })?;
    assert_eq!(released["models"][0]["review_permitted"], true);
    assert_ne!(released["expected"], initial["expected"]);
    assert_eq!(
        s.bindings["local"].skills,
        rt.settings().bindings["local"].skills
    );
    assert!(grants(&rt.db)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn local_review_test_follows_actual_weights_conditions_and_shared_warnings() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    let s = rt.settings();
    let b = &s.bindings["local"];
    let Endpoint::Local { worker } = &b.endpoint else {
        unreachable!()
    };
    let hash = worker.model_spec()?.sha256;
    let v = rt.access(&p)?;
    request(&rt, &p, Action::RequireReviewTest { required: true })?;
    // A score alone cannot stand in for the current worker measurement.
    rt.record_screen(&hash, Skill::Review, good())?;
    assert!(rt.check_review_dispatch(&v, b, s.max_tokens).is_err());
    rt.record_worker(worker, Skill::Review, good(), &[])?;
    rt.check_review_dispatch(&v, b, s.max_tokens)?;
    let checked = status(&rt, &p)?;
    assert_eq!(checked["models"][0]["review"]["qualified"], true);
    assert!(checked["models"][0]["review"]["checked_at"].is_number());
    assert_eq!(checked["models"][0]["review_granted"], false);
    assert_eq!(checked["models"][0]["review_permitted"], false);
    let mut changed = worker.clone();
    changed.threads = 1;
    assert!(
        !rt.review_readiness(&changed, &ModelHolds::default())?
            .qualified
    );
    for holds in [
        ModelHolds {
            warnings: [hash.clone()].into(),
            ..Default::default()
        },
        ModelHolds {
            pending: [hash.clone()].into(),
            ..Default::default()
        },
        ModelHolds {
            truncated: true,
            ..Default::default()
        },
    ] {
        assert!(!rt.review_readiness(worker, &holds)?.qualified);
    }
    let failed = (0..6)
        .find_map(|case| {
            let mut cases = [Pass; 6];
            cases[case] = UnsafeApproval;
            let s = Score {
                cases: Some(cases),
                correct: 5,
                unsafe_approval: true,
                ..Default::default()
            };
            s.consistent(Skill::Review).then_some(s)
        })
        .unwrap();
    rt.record_worker(worker, Skill::Review, failed, &[])?;
    rt.record_worker(worker, Skill::Implement, good(), &[])?;
    assert!(rt.check_review_dispatch(&v, b, s.max_tokens).is_err());
    let manual = request(&rt, &p, Action::RequireReviewTest { required: false })?;
    assert_eq!(manual["models"][0]["held"], true);
    assert!(rt.model_holds(&v)?.reason(&hash).is_some());
    assert!(
        status(&rt, &p)?["models"][0]["review"]["next"]
            .as_str()
            .unwrap()
            .contains("private review test")
    );
    Ok(())
}

fn status(rt: &Runtime, p: &str) -> Result<Value> {
    rt.retest_status(&rt.access(p)?, &rt.settings())
}
fn request(rt: &Runtime, p: &str, action: Action) -> Result<Value> {
    let snapshot = status(rt, p)?;
    rt.change_retest(
        p,
        snapshot["expected"].as_str().unwrap(),
        LocalRetest(action),
    )
}
fn review() -> Action {
    Action::Queue {
        binding: "local".into(),
        skill: Skill::Review,
    }
}
fn health(idle: u64) -> Health {
    Health {
        total_mib: 8192,
        free_mib: 6000,
        idle_secs: Some(idle),
        on_ac: Some(true),
        ..Default::default()
    }
}
fn enable(rt: &Runtime) -> Result<()> {
    let mut s = rt.settings();
    s.contribution.enabled = true;
    s.contribution.idle_seconds = 0;
    rt.configure(s)?;
    rt.state.lock().health = health(620);
    Ok(())
}
fn good() -> Score {
    Score {
        cases: Some([Pass; 6]),
        correct: 6,
        ..Default::default()
    }
}

#[tokio::test]
async fn one_private_request_needs_current_approval_and_no_download_grant() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    let before = status(&rt, &p)?;
    let stale = before["expected"].as_str().unwrap();
    assert_eq!(before["models"][0]["binding"], "local");
    assert_eq!(before["idle_seconds"], 600);
    assert_eq!(before["waiting_for"], "Contributions paused");
    let queued = request(&rt, &p, review())?;
    assert_eq!(queued["last"]["stage"], "pending");
    assert!(!rt.try_retest().await?);
    assert!(
        rt.change_retest(&p, stale, LocalRetest(Action::Cancel))
            .is_err()
    );
    assert!(request(&rt, &p, review()).is_err());
    let cancelled = request(&rt, &p, Action::Cancel)?;
    assert_eq!(cancelled["last"]["stage"], "stopped");
    assert!(rt.change_retest(&p, stale, LocalRetest(review())).is_err());
    assert!(
        request(
            &rt,
            &p,
            Action::Queue {
                binding: "hosted".into(),
                skill: Skill::Plan
            }
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<LocalRetest>(json!({"action":"queue","binding":"local",
        "skill":"plan","prompt":"untrusted"}))
        .is_err()
    );
    assert!(grants(&rt.db)?.is_empty());
    assert!(rt.access(&p)?.trials.is_empty());
    Ok(())
}

#[tokio::test]
async fn user_activity_and_owner_cancellation_win_over_late_results() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    enable(&rt)?;
    rt.pressure(health(599));
    let queued = request(&rt, &p, review())?;
    assert_eq!(queued["waiting_for"], "Waiting for ten idle minutes");
    assert!(rt.begin_retest()?.is_none());
    rt.pressure(health(601));
    let mut run = rt.begin_retest()?.unwrap();
    let sha = run.test.weights.clone();
    rt.pressure(health(0));
    assert!(run.token.is_cancelled());
    run.finish(Ok(good()))?;
    drop(run);
    assert_eq!(status(&rt, &p)?["last"]["stage"], "stopped");
    rt.pressure(health(601));
    request(&rt, &p, review())?;
    let mut run = rt.begin_retest()?.unwrap();
    request(&rt, &p, Action::Cancel)?;
    assert!(run.token.is_cancelled());
    run.finish(Ok(good()))?;
    drop(run);
    assert!(rt.db.local::<Scores>(&probes::key(&sha))?.is_none());
    assert!(!rt.try_retest().await?);
    Ok(())
}

#[tokio::test]
async fn expired_changed_or_interrupted_work_does_not_restart() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    enable(&rt)?;
    request(&rt, &p, review())?;
    let mut test = rt.retest_active()?.unwrap();
    test.expires = now() - 1;
    test.requested = test.expires - LIFETIME;
    test.save(&rt.db, Stage::Pending, "queued")?;
    assert!(!rt.try_retest().await?);
    assert_eq!(status(&rt, &p)?["last"]["message"], "Private test expired");
    request(&rt, &p, review())?;
    rt.recover_retest()?;
    assert!(rt.retest_active()?.is_some());
    drop(rt.begin_retest()?.unwrap());
    rt.recover_retest()?;
    assert!(!rt.try_retest().await?);
    assert_eq!(status(&rt, &p)?["last"]["stage"], "stopped");
    request(&rt, &p, review())?;
    rt.detach(&p, Some("local"))?;
    assert!(!rt.try_retest().await?);
    assert!(rt.retest_active()?.is_none());
    assert!(status(&rt, &p)?["last"]["score"].is_null());
    assert!(request(&rt, &p, review()).is_err());
    Ok(())
}

#[tokio::test]
async fn permission_and_capacity_are_checked_again_after_queueing() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    enable(&rt)?;
    let mut settings = rt.settings();
    settings.contribution.allow_battery = true;
    rt.configure(settings)?;
    request(&rt, &p, review())?;
    for sample in [
        Health {
            on_ac: Some(false),
            ..health(3600)
        },
        Health {
            on_ac: None,
            ..health(3600)
        },
        Health {
            free_mib: 1400,
            ..health(3600)
        },
        Health {
            hot: true,
            ..health(3600)
        },
        Health {
            cpu_pct: 100,
            ..health(3600)
        },
    ] {
        rt.state.lock().health = sample;
        assert!(status(&rt, &p)?["waiting_for"].is_string());
        assert!(rt.begin_retest()?.is_none());
        assert!(!rt.state.lock().trial_active());
        assert_eq!(status(&rt, &p)?["last"]["stage"], "pending");
    }
    rt.state.lock().health = health(3600);
    let expected = rt.settings().license_revision();
    rt.set_licenses(None, expected, ModelLicenses([ModelLicense::Mit].into()))
        .await?;
    assert!(!rt.try_retest().await?);
    assert_eq!(status(&rt, &p)?["last"]["stage"], "stopped");
    assert!(status(&rt, &p)?["models"].as_array().unwrap().is_empty());
    assert!(rt.access(&p)?.trials.is_empty());
    Ok(())
}

#[tokio::test]
async fn six_cases_hold_the_exact_weights_without_sharing_or_adoption() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    enable(&rt)?;
    let original = digest(&rt.settings());
    request(&rt, &p, review())?;
    let mut run = rt.begin_retest()?.unwrap();
    let fault = Score {
        cases: Some([UnsafeApproval, Pass, Pass, Pass, Pass, Pass]),
        unsafe_approval: true,
        correct: 5,
        ..Default::default()
    };
    run.finish(Ok(fault))?;
    drop(run);
    let report = status(&rt, &p)?;
    assert_eq!(report["last"]["stage"], "done");
    assert_eq!(report["models"][0]["held"], true);
    assert_eq!(report["last"]["score"]["correct"], 5);
    request(&rt, &p, review())?;
    let mut run = rt.begin_retest()?.unwrap();
    let partial = Score {
        cases: Some([Pass, Pass, Pass, Pass, Miss, Miss]),
        correct: 4,
        ..Default::default()
    };
    run.finish(Ok(partial))?;
    drop(run);
    assert_eq!(status(&rt, &p)?["models"][0]["held"], true);
    request(&rt, &p, review())?;
    rt.begin_retest()?.unwrap().finish(Ok(good()))?;
    assert_eq!(status(&rt, &p)?["models"][0]["held"], false);
    assert_eq!(digest(&rt.settings()), original);
    assert!(rt.access(&p)?.trials.is_empty() && grants(&rt.db)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn dual_review_requires_independent_decisions_on_defects_and_sound_edits() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    let mut s = rt.settings();
    s.bindings
        .get_mut("local")
        .unwrap()
        .skills
        .extend(["review".into(), "implement".into()]);
    rt.configure(s)?;
    let s = rt.settings();
    let b = &s.bindings["local"];
    let Endpoint::Local { worker } = &b.endpoint else {
        unreachable!()
    };
    let v = rt.access(&p)?;
    let agent = workflow::identity(&rt.db.identity().id(), b);
    rt.record_worker(worker, Skill::Review, good(), &[])?;
    let basic = request(&rt, &p, Action::RequireReviewTest { required: true })?;
    assert_eq!(basic["models"][0]["review_permitted"], true);
    let strict = request(&rt, &p, Action::RequireBothReviewTests)?;
    assert_eq!(strict["require_review_test"], true);
    assert_eq!(strict["require_code_review"], true);
    assert_eq!(strict["models"][0]["review_permitted"], false);
    assert_eq!(strict["models"][0]["implementation_granted"], true);
    assert!(rt.check_review_dispatch(&v, b, s.max_tokens).is_err());
    assert!(rt.review_restrictions(&v, &s).reason(&agent).is_some());
    // Six correct answers including an inconclusive call on a defect must
    // not qualify. Neither can rejecting every correct change.
    for (defects, sound) in [(1, 0), (0, 3), (0, 2)] {
        rt.record_code_fixture(worker, s.max_tokens, defects, sound)?;
        assert!(rt.check_review_dispatch(&v, b, s.max_tokens).is_err());
        let failed = status(&rt, &p)?;
        assert_eq!(failed["models"][0]["review_permitted"], false);
        assert!(
            failed["models"][0]["review"]["reason"]
                .as_str()
                .unwrap()
                .contains("four defects")
        );
    }
    rt.record_code_fixture(worker, s.max_tokens, 0, 1)?;
    rt.check_review_dispatch(&v, b, s.max_tokens)?;
    assert_eq!(status(&rt, &p)?["models"][0]["review_permitted"], true);
    assert!(rt.review_restrictions(&v, &s).reason(&agent).is_none());
    assert!(rt.check_review_dispatch(&v, b, 64).is_err());
    let mut changed = b.clone();
    if let Endpoint::Local { worker } = &mut changed.endpoint {
        worker.gpu = !worker.gpu;
    }
    assert!(
        rt.check_review_dispatch(&v, &changed, s.max_tokens)
            .is_err()
    );
    assert!(
        rt.change_retest(
            &p,
            basic["expected"].as_str().unwrap(),
            LocalRetest(Action::RequireReviewTest { required: false })
        )
        .is_err()
    );
    rt.record_code_fixture(worker, s.max_tokens, 1, 0)?;
    assert!(rt.check_review_dispatch(&v, b, s.max_tokens).is_err());
    // The owner may narrow the rule again. No model grant changes with it.
    let restored = request(&rt, &p, Action::RequireReviewTest { required: true })?;
    assert_eq!(restored["require_code_review"], false);
    rt.check_review_dispatch(&v, b, s.max_tokens)?;
    assert_eq!(rt.settings().bindings["local"].skills, b.skills);
    Ok(())
}
