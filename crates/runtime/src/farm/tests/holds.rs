use super::*;

fn create(case: &Example, title: &str, mode: Mode, approval: Option<&str>) -> Result<Value> {
    case.rt.farm_request(serde_json::from_value(json!({
        "action":"create_held","approval":approval,
        "draft":{"project":case.project,"title":title,"mode":mode,"priority":"directed"}
    }))?)
}

#[test]
fn new_objective_replicates_but_local_payment_terms_stay_on_the_originator() -> Result<()> {
    for mode in [Mode::Reward, Mode::Funded] {
        let case = Example::mode(&Identity::generate().id(), Mode::Personal)?;
        let rt = &case.rt;
        let p = &case.project;
        let peer = Store::open(case._dir.path().join("peer"), Identity::generate())?;
        let invitation = rt.db.invite(
            p,
            kithrail_core::Grant {
                device: peer.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            600,
        )?;
        peer.join(&rt.db.identity().id(), &invitation)?;
        let before = rt.db.record_ids(p)?;
        let other = case.job();
        let title = "Explain the sorting algorithm to a new maintainer";
        let preview = create(&case, title, mode, None)?;
        assert_eq!(preview["applied"], false);
        assert!(preview["objective"].is_null());
        assert_eq!(rt.db.record_ids(p)?, before);
        assert!(Queue::load(&rt.db)?.conditions.holds.is_empty());
        let token = preview["approval"].as_str().unwrap();
        let response = create(&case, title, mode, Some(token))?;
        assert_eq!(response["applied"], true);
        assert!(create(&case, title, mode, Some(token)).is_err());
        let objective = response["objective"].as_str().unwrap();
        let mut plan = case.job();
        plan.task = None;
        plan.op = Operation::Plan {
            objective: objective.into(),
            revision: 1,
        };
        let view = rt.db.view(p)?;
        assert_eq!(view.objectives[objective].title, title);
        assert!(!rt.state.lock().farm.accepts(&view, &plan));
        assert!(rt.state.lock().farm.accepts(&view, &other));
        assert!(rt.settings().contribution.enabled);
        assert_eq!(rt.reward_status()?["state"], "unanswered");
        let records = rt.db.records(p, &rt.db.record_ids(p)?)?;
        assert_eq!(records.len(), before.len() + 1);
        let event = records
            .iter()
            .find(|r| {
                matches!(&r.value.action,
            Action::Objective { id, .. } if id == objective)
            })
            .unwrap();
        let shared = serde_json::to_string(event)?;
        assert!(
            !shared.contains(token)
                && !shared.contains("create_held")
                && !shared.contains("\"mode\"")
        );
        peer.ingest(p, &records)?;
        assert_eq!(peer.view(p)?.objectives[objective].title, title);
        assert!(peer.local::<Conditions>(KEY)?.is_none());
        let next = Runtime::new(rt.db.clone(), case._dir.path().into(), None)?;
        let status = next.farm_request(Request::Status)?;
        assert_eq!(status["holds"][0]["objective"], objective);
        assert_eq!(status["holds"][0]["mode"], json!(mode));
        assert_eq!(status["grants"], json!([]));
        assert!(!next.state.lock().farm.accepts(&view, &plan));
        assert!(next.state.lock().farm.accepts(&view, &other));
    }
    Ok(())
}

#[test]
fn stale_or_failed_held_creation_leaves_no_objective_or_orphan_hold() -> Result<()> {
    let case = Example::mode(&Identity::generate().id(), Mode::Personal)?;
    let title = "Check the current sorting rules";
    for mode in [Mode::Personal, Mode::Volunteer] {
        assert!(create(&case, title, mode, None).is_err());
    }
    let preview = || create(&case, title, Mode::Reward, None);
    let offer = preview()?;
    assert!(create(&case, title, Mode::Funded, offer["approval"].as_str()).is_err());
    let offer = preview()?;
    assert!(create(&case, "New terms", Mode::Reward, offer["approval"].as_str()).is_err());
    let offer = preview()?;
    let p = &case.project;
    let db = &case.rt.db;
    db.append(p, Action::Pause { paused: true })?;
    assert!(create(&case, title, Mode::Reward, offer["approval"].as_str()).is_err());
    let offer = preview()?;
    db.append(
        p,
        Action::Objective {
            id: "peer".into(),
            title: title.into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    let before = db.record_ids(p)?;
    assert!(create(&case, title, Mode::Reward, offer["approval"].as_str()).is_err());
    assert_eq!(db.record_ids(p)?, before);
    assert_eq!(case.rt.farm_request(Request::Status)?["holds"], json!([]));
    assert!(Queue::load(db)?.conditions.holds.is_empty());
    Ok(())
}

fn request(case: &Example, revision: u32, mode: Mode, approval: Option<&str>) -> Request {
    Request::HoldObjective {
        project: case.project.clone(),
        objective: "goal".into(),
        revision,
        mode,
        approval: approval.map(str::to_owned),
    }
}

fn place(case: &Example, revision: u32, mode: Mode) -> Result<Id> {
    let before = case.rt.farm_request(Request::Status)?;
    let mut review = case.rt.farm_request(request(case, revision, mode, None))?;
    assert_eq!(review["applied"], false);
    assert_eq!(review["mode"], json!(mode));
    assert_eq!(review["project_spec"], digest(&case.view.spec));
    assert_eq!(review["device"], case.rt.db.identity().id());
    assert_eq!(case.rt.farm_request(Request::Status)?, before);
    let approve = || request(case, revision, mode, review["approval"].as_str());
    let accepted = case.rt.farm_request(approve())?;
    assert!(case.rt.farm_request(approve()).is_err());
    review["applied"] = json!(true);
    assert_eq!(accepted, review);
    let current = case.rt.farm_request(Request::Status)?;
    assert_eq!(current["grants"], before["grants"]);
    assert_eq!(current["active"], json!([]));
    let held = &current["holds"][0];
    assert_eq!(held["project"], case.project);
    assert_eq!(held["objective"], "goal");
    assert_eq!(held["mode"], json!(mode));
    assert!(Queue::load(&case.rt.db)?.conditions.used.is_empty());
    Ok(held["expected"]
        .as_str()
        .context("expected hold revision")?
        .into())
}

fn release(case: &Example, expected: &str, acknowledge_unpaid: bool) -> Request {
    Request::Release {
        project: case.project.clone(),
        objective: "goal".into(),
        expected: expected.into(),
        acknowledge_unpaid,
    }
}

fn revise(case: &Example) -> Result<()> {
    case.rt.db.append(
        &case.project,
        Action::Objective {
            id: "goal".into(),
            title: "Document sorting revisions".into(),
            priority: Priority::Directed,
            revision: 2,
        },
    )?;
    Ok(())
}

#[test]
fn first_hold_invalidates_old_inspections_for_only_its_own_objective() -> Result<()> {
    for mode in [Mode::Reward, Mode::Funded] {
        let signer = Identity::generate();
        let case = Example::mode(&signer.id(), mode)?;
        let rt = &case.rt;
        let p = &case.project;
        let other = rt
            .db
            .create(ProjectSpec::observe("Separate", "Release notes."))?;
        for (project, objective) in [(p, "other"), (&other, "goal")] {
            rt.db.append(
                project,
                Action::Objective {
                    id: objective.into(),
                    title: "Check release notes".into(),
                    priority: Priority::Directed,
                    revision: 1,
                },
            )?;
            rt.db.append(
                project,
                Action::Plan {
                    objective: objective.into(),
                    revision: 1,
                    tasks: vec![case.view.tasks[&case.task].work.clone()],
                },
            )?;
        }
        let here = rt.db.view(p)?;
        let elsewhere = rt.db.view(&other)?;
        let untouched = || {
            let mut request = case.inspection(false);
            if let Request::Inspect { objective, .. } = &mut request {
                *objective = "other".into();
            }
            rt.farm_request(request)
        };
        let other_scope = untouched()?;
        let prior = case.lease(&signer, 60)?;
        let job = case.job();
        let held = place(&case, 1, mode)?;
        {
            let state = rt.state.lock();
            assert!(!state.farm.accepts(&here, &job));
            assert!(rt.check_farm_job(&state, &here, &job).is_err());
            // Same project and different task, then exact same objective
            // and task IDs on another project. Neither is held locally.
            let mut unrelated = job.clone();
            unrelated.task = Some(task_id("other", 1, "guide"));
            assert!(state.farm.accepts(&here, &unrelated));
            unrelated.project = other.clone();
            unrelated.task = Some(case.task.clone());
            assert!(state.farm.accepts(&elsewhere, &unrelated));
        }
        assert_eq!(untouched()?, other_scope);
        assert!(case.submit(&prior).is_err());
        let fresh = case.lease(&signer, 60)?;
        assert_ne!(fresh.value.scope, prior.value.scope);
        case.submit(&fresh)?;
        let pending = case.lease(&signer, 120)?;
        rt.check_farm_job(&rt.state.lock(), &here, &job)?;
        assert!(rt.farm_request(release(&case, &held, true)).is_err());
        rt.farm_request(Request::Stop {
            id: fresh.value.nonce,
        })?;
        assert!(rt.farm_request(release(&case, &held, true)).is_err());
        let status = rt.farm_request(Request::Status)?;
        let current = status["holds"][0]["expected"].as_str().unwrap();
        assert_ne!(current, held);
        rt.farm_request(release(&case, current, true))?;
        assert!(case.submit(&pending).is_err());
        assert_eq!(untouched()?, other_scope);
        assert!(rt.state.lock().farm.accepts(&here, &job));
        // While the owner reviews the first objective again, a different
        // one receives its own permit. The two decisions must coexist.
        let review = rt.farm_request(request(&case, 1, mode, None))?;
        let mut packet = other_scope;
        packet["issued_at"] = json!(now());
        packet["expires_at"] = json!(now() + 60);
        packet["nonce"] = json!(digest(&id()));
        case.submit(&signer.sign(DOMAIN, serde_json::from_value(packet)?))?;
        rt.farm_request(request(&case, 1, mode, review["approval"].as_str()))?;
        let status = rt.farm_request(Request::Status)?;
        assert_eq!(status["holds"].as_array().unwrap().len(), 2);
        assert_eq!(status["active"][0]["objective"], "other");
    }
    Ok(())
}

#[test]
fn wallet_free_hold_survives_restart_and_requires_explicit_release() -> Result<()> {
    let case = Example::mode(&Identity::generate().id(), Mode::Personal)?;
    let rt = &case.rt;
    let p = &case.project;
    rt.farm_request(Request::Revoke { project: p.clone() })?;
    let mut rules = rt.settings().contribution;
    rules.enabled = false;
    rt.contribution(rules, None, None)?;
    revise(&case)?;
    rt.db.append(p, Action::Pause { paused: true })?;
    let ids = rt.db.record_ids(p)?;
    let expected = place(&case, 2, Mode::Funded)?;
    assert_eq!(rt.db.record_ids(p)?, ids);
    assert_eq!(rt.reward_status()?["state"], "unanswered");
    let next = Runtime::new(rt.db.clone(), case._dir.path().into(), None)?;
    let status = next.farm_request(Request::Status)?;
    assert_eq!(status["holds"][0]["expected"], expected);
    assert_eq!(status["grants"], json!([]));
    let mut job = case.job();
    job.op = Operation::Plan {
        objective: "goal".into(),
        revision: 2,
    };
    job.task = None;
    next.db.append(p, Action::Pause { paused: false })?;
    let view = next.db.view(p)?;
    assert!(!next.state.lock().farm.accepts(&view, &job));
    let plan = |approval| {
        next.farm_request(Request::PlanHeld {
            project: p.clone(),
            objective: "goal".into(),
            expected: expected.clone(),
            approval,
        })
    };
    let preview = plan(None)?;
    plan(Some(preview["approval"].as_str().unwrap().to_owned()))?;
    let planned = next.db.view(p)?;
    job.task = Some(
        planned
            .tasks
            .values()
            .find(|t| t.revision == 2)
            .unwrap()
            .id
            .clone(),
    );
    job.op = case.job().op;
    assert!(!next.state.lock().farm.accepts(&planned, &job));
    assert!(next.farm_request(release(&case, &expected, false)).is_err());
    assert!(
        next.farm_request(release(&case, &digest(&id()), true))
            .is_err()
    );
    assert!(next.state.lock().jobs.is_empty());
    next.farm_request(release(&case, &expected, true))?;
    assert!(next.state.lock().farm.accepts(&planned, &job));
    assert!(Queue::load(&next.db)?.conditions.holds.is_empty());
    assert!(!next.settings().contribution.enabled);
    Ok(())
}

#[test]
fn changing_the_review_or_starting_provider_work_prevents_a_hold() -> Result<()> {
    let case = Example::mode(&Identity::generate().id(), Mode::Volunteer)?;
    let rt = &case.rt;
    let preview = || rt.farm_request(request(&case, 1, Mode::Reward, None));
    let apply =
        |p: &Value| rt.farm_request(request(&case, 1, Mode::Reward, p["approval"].as_str()));
    for mode in [Mode::Personal, Mode::Volunteer] {
        assert!(rt.farm_request(request(&case, 1, mode, None)).is_err());
    }
    let revoked = preview()?;
    let assignment = rt
        .state
        .lock()
        .settings
        .projects
        .remove(&case.project)
        .unwrap();
    assert!(apply(&revoked).is_err());
    assert!(preview().is_err());
    rt.state
        .lock()
        .settings
        .projects
        .insert(case.project.clone(), assignment);
    let cancelled = preview()?;
    let updated = preview()?;
    assert_ne!(cancelled["approval"], updated["approval"]);
    assert!(apply(&cancelled).is_err());
    assert!(apply(&updated).is_err());
    let review = preview()?;
    assert!(
        rt.farm_request(request(&case, 1, Mode::Funded, review["approval"].as_str()))
            .is_err()
    );
    let mut job = case.job();
    for planning in [false, true] {
        if planning {
            job.op = Operation::Plan {
                objective: "goal".into(),
                revision: 1,
            };
            job.task = None;
        }
        let review = preview()?;
        rt.state.lock().jobs.insert(job.key.clone(), job.clone());
        assert!(apply(&review).is_err());
        assert!(preview().is_err());
        assert!(!job.token.is_cancelled());
        rt.state.lock().jobs.clear();
    }
    let stale = preview()?;
    revise(&case)?;
    assert!(apply(&stale).is_err());
    assert!(preview().is_err());
    let current = rt.farm_request(request(&case, 2, Mode::Reward, None))?;
    rt.db
        .append(&case.project, Action::Pause { paused: true })?;
    assert!(
        rt.farm_request(request(
            &case,
            2,
            Mode::Reward,
            current["approval"].as_str()
        ))
        .is_err()
    );
    assert!(Queue::load(&rt.db)?.conditions.holds.is_empty());
    Ok(())
}

#[test]
fn stale_local_writes_cannot_overwrite_a_new_restriction() -> Result<()> {
    let case = Example::mode(&Identity::generate().id(), Mode::Personal)?;
    let rt = &case.rt;
    let other = Runtime::new(rt.db.clone(), case._dir.path().into(), None)?;
    let old = other.farm_request(request(&case, 1, Mode::Reward, None))?;
    let expected = place(&case, 1, Mode::Funded)?;
    assert!(
        other
            .farm_request(request(&case, 1, Mode::Reward, old["approval"].as_str()))
            .is_err()
    );
    assert!(
        other
            .farm_request(Request::Stop { id: digest(&id()) })
            .is_err()
    );
    assert!(
        rt.farm_request(request(&case, 1, Mode::Reward, None))
            .is_err()
    );
    assert!(case.inspect().is_err());
    let status = Queue::load(&rt.db)?.status();
    assert_eq!(status["holds"][0]["expected"], expected);
    assert_eq!(status["holds"][0]["mode"], "funded");
    Ok(())
}
