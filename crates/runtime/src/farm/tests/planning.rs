use super::*;

fn revise(case: &Example, revision: u32) -> Result<()> {
    case.rt.db.append(
        &case.project,
        Action::Objective {
            id: "goal".into(),
            title: format!("Document stable sorting behavior for edition {revision}"),
            priority: Priority::Directed,
            revision,
        },
    )?;
    Ok(())
}

fn held(case: &Example, signer: &Identity) -> Result<(Id, Signed<Permit>)> {
    case.submit(&case.lease(signer, 60)?)?;
    let old = case.lease(signer, 90)?;
    assert!(case.rt.farm_request(Request::Status)?["holds"][0]["expected"].is_null());
    revise(case, 2)?;
    let s = case.rt.farm_request(Request::Status)?;
    assert_eq!(s["active"], json!([]));
    assert!(case.inspect().is_err());
    Ok((
        s["holds"][0]["expected"]
            .as_str()
            .context("missing revision")?
            .into(),
        old,
    ))
}

fn request(case: &Example, expected: &str, approval: Option<&str>) -> Request {
    Request::PlanHeld {
        project: case.project.clone(),
        objective: "goal".into(),
        expected: expected.into(),
        approval: approval.map(str::to_owned),
    }
}

#[test]
fn replanning_never_releases_or_spends_and_survives_restart() -> Result<()> {
    for mode in [Mode::Funded, Mode::Reward, Mode::Volunteer, Mode::Personal] {
        let signer = Identity::generate();
        let case = Example::mode(&signer.id(), mode)?;
        let (hold, pending) = held(&case, &signer)?;
        let before = case.rt.farm_request(Request::Status)?;
        let db = &case.rt.db;
        let p = &case.project;
        let records = db.record_ids(p)?;
        let mut job = case.job();
        job.op = Operation::Plan {
            objective: "goal".into(),
            revision: 2,
        };
        job.task = None;
        assert!(!case.rt.state.lock().farm.accepts(&db.view(p)?, &job));
        let mut preview = case.rt.farm_request(request(&case, &hold, None))?;
        assert_eq!(preview["applied"], false);
        assert_eq!(preview["revision"], 2);
        assert_eq!(preview["mode"], json!(mode));
        assert_eq!(db.record_ids(p)?, records);
        let approval = preview["approval"]
            .as_str()
            .context("missing approval")?
            .to_owned();
        assert_ne!(approval, hold);
        assert!(
            case.rt
                .farm_request(request(&case, &hold, Some(&hold)))
                .is_err()
        );
        assert!(
            case.rt
                .farm_request(request(&case, &approval, None))
                .is_err()
        );

        // No scheduler survives restart. The encrypted local condition does.
        let next = Runtime::new(db.clone(), case._dir.path().to_path_buf(), None)?;
        let apply = || next.farm_request(request(&case, &hold, Some(&approval)));
        preview["applied"] = json!(true);
        assert_eq!(apply()?, preview);
        assert!(apply().is_err());
        assert_eq!(db.record_ids(p)?.len(), records.len() + 2);
        let view = db.view(p)?;
        assert!(view.objectives["goal"].planned);
        let tasks: Vec<Work> = serde_json::from_value(preview["tasks"].clone())?;
        assert!(!tasks.is_empty());
        let note = view.knowledge.values().next().context("missing decision")?;
        for work in tasks {
            let id = task_id("goal", 2, &work.key);
            assert!(note.links.contains(&id));
            assert_eq!(view.tasks[&id].work.title, work.title);
            job.task = Some(id);
            job.op = Operation::Implement {
                attempt: "new".into(),
                score: 75,
            };
            assert!(!next.state.lock().farm.accepts(&view, &job));
        }
        assert_eq!(
            next.farm_request(Request::Status)?["holds"],
            before["holds"]
        );
        assert_eq!(Queue::load(db)?.status()["holds"], before["holds"]);
        assert!(next.state.lock().jobs.is_empty());
        assert!(case.submit(&pending).is_err());
        // A newly inspected offer can still resume this objective.
        let new = case.lease(&signer, 60)?;
        assert_ne!(new.value.scope, pending.value.scope);
        case.submit(&new)?;
        assert!(
            case.rt
                .farm_request(request(&case, &hold, Some(&approval)))
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn change_pause_and_release_each_invalidate_a_preview() -> Result<()> {
    let signer = Identity::generate();
    let case = Example::setup(&signer.id())?;
    let (hold, _) = held(&case, &signer)?;
    let p = &case.project;
    let plan = |a: Option<&str>| case.rt.farm_request(request(&case, &hold, a));
    let initial = plan(None)?;
    revise(&case, 3)?;
    assert!(plan(initial["approval"].as_str()).is_err());
    let revised = plan(None)?;
    assert_ne!(initial["approval"], revised["approval"]);
    case.rt.db.append(p, Action::Pause { paused: true })?;
    assert!(plan(None).is_err());
    case.rt.db.append(p, Action::Pause { paused: false })?;
    assert!(plan(revised["approval"].as_str()).is_err());
    let current = plan(None)?;
    assert_eq!(current["revision"], 3);
    assert!(!case.rt.db.view(p)?.objectives["goal"].planned);
    case.rt.farm_request(Request::Release {
        project: p.clone(),
        objective: "goal".into(),
        expected: hold.clone(),
        acknowledge_unpaid: true,
    })?;
    assert!(plan(current["approval"].as_str()).is_err());
    assert!(!case.rt.db.view(p)?.objectives["goal"].planned);
    Ok(())
}

#[test]
fn peer_plan_before_approval_prevents_a_duplicate() -> Result<()> {
    let signer = Identity::generate();
    let case = Example::build(&signer.id(), Mode::Reward, None, true)?;
    let (hold, _) = held(&case, &signer)?;
    let p = &case.project;
    let peer = &case._reviewers[0];
    let db = &case.rt.db;
    let preview = case.rt.farm_request(request(&case, &hold, None))?;
    peer.ingest(p, &db.records(p, &db.record_ids(p)?)?)?;
    let tasks = serde_json::from_value(preview["tasks"].clone())?;
    let record = peer.append(
        p,
        Action::Plan {
            objective: "goal".into(),
            revision: 2,
            tasks,
        },
    )?;
    db.ingest(p, &[record])?;
    let ids = db.record_ids(p)?;
    assert!(
        case.rt
            .farm_request(request(&case, &hold, preview["approval"].as_str()))
            .is_err()
    );
    assert_eq!(db.record_ids(p)?, ids);
    assert_eq!(
        case.rt.farm_request(Request::Status)?["holds"][0]["expected"],
        hold
    );
    assert!(db.view(p)?.objectives["goal"].planned);
    Ok(())
}

#[test]
fn planning_cannot_supply_work_or_change_terms() {
    let mut body = json!({"action":"plan_held","project":"p","objective":"o","expected":"digest"});
    assert!(matches!(
        serde_json::from_value(body.clone()),
        Ok(Request::PlanHeld { approval: None, .. })
    ));
    for key in ["tasks", "mode", "acknowledge_unpaid", "signer", "permit"] {
        body[key] = json!(true);
        assert!(serde_json::from_value::<Request>(body.clone()).is_err());
        body.as_object_mut().unwrap().remove(key);
    }
}
