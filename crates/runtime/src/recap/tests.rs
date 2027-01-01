use super::*;
use kithrail_identity::Identity;

fn goal(index: usize, revision: u32) -> Action {
    Action::Objective {
        id: format!("station{index}"),
        revision,
        title: format!("Check station {index}\n\nuntrusted body text"),
        priority: if index == 1 {
            Priority::Critical
        } else {
            Priority::Directed
        },
    }
}

#[test]
fn catch_up_is_scoped_bounded_and_durable_without_altering_signed_history() -> Result<()> {
    let root = tempfile::tempdir()?;
    let id = Identity::generate();
    let open = || {
        Runtime::new(
            Store::open(root.path().join("db"), id.clone())?,
            root.path().into(),
            None,
        )
    };
    let rt = open()?;
    let a = rt.db.create(crate::tests::project())?;
    let b = rt.db.create(crate::tests::project())?;
    for n in 1..=PAGE {
        rt.event(&a, goal(n, 1))?;
    }
    rt.event(&b, goal(PAGE + 1, 1))?;
    let first = rt.recap(None, false, None, None)?;
    assert_eq!(first["total"], PAGE + 1);
    assert_eq!(first["changed"], PAGE + 1);
    assert_eq!(first["items"].as_array().unwrap().len(), PAGE);
    assert_eq!(first["items"][0]["objective"], "station1");
    assert!(!first.to_string().contains("untrusted"));
    let last = rt.recap(None, false, first["next"].as_str(), None)?;
    assert_eq!(last["items"].as_array().unwrap().len(), 1);
    assert!(
        rt.recap(Some(&b), false, None, first["revision"].as_str())
            .is_err()
    );
    assert!(
        rt.recap(None, true, None, first["revision"].as_str())
            .is_err()
    );
    assert!(rt.recap(None, false, Some("2.invalid"), None).is_err());
    rt.event(&a, goal(1, 2))?;
    assert!(rt.recap(None, false, first["next"].as_str(), None).is_err());
    assert!(
        rt.recap(None, false, None, first["revision"].as_str())
            .is_err()
    );
    let prior = rt.db.record_ids(&a)?;
    let fresh = rt.recap(None, false, None, None)?;
    let changed = rt.recap(None, false, None, fresh["revision"].as_str())?;
    assert_eq!(changed["marked"], PAGE);
    assert!(
        rt.recap(None, false, None, fresh["revision"].as_str())
            .is_err()
    );
    assert_eq!(rt.db.record_ids(&a)?, prior);
    drop(rt);
    let rt = open()?;
    let one = rt.recap(None, false, None, None)?;
    assert_eq!(one["changed"], 1);
    rt.recap(None, false, None, one["revision"].as_str())?;
    assert_eq!(rt.recap(None, false, None, None)?["changed"], 0);
    rt.event(&a, goal(1, 3))?;
    let updates = rt.recap(Some(&a), false, None, None)?;
    assert_eq!(updates["changed"], 1);
    assert_eq!(updates["items"][0]["revision"], 3);
    assert_eq!(rt.recap(Some(&b), false, None, None)?["changed"], 0);
    Ok(())
}

#[test]
fn a_parallel_task_cannot_hide_a_question_or_acknowledge_work_on_another_device() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = Store::open(root.path().join("owner"), Identity::generate())?;
    let peer = Store::open(root.path().join("observer"), Identity::generate())?;
    let project = owner.create(crate::tests::project())?;
    let grant = Grant {
        device: peer.identity().device(),
        role: Role::Contributor,
        trusted: false,
        expires: 0,
    };
    peer.join(&owner.identity().id(), &owner.invite(&project, grant, 600)?)?;
    owner.append(&project, goal(2, 1))?;
    owner.append(
        &project,
        Action::Plan {
            objective: "station2".into(),
            revision: 1,
            tasks: (1..=2)
                .map(|n| Work {
                    key: format!("map{n}"),
                    title: format!("Check platform {n}"),
                    domain: "code".into(),
                    depends: vec![],
                    criteria: vec!["Preserve existing timetables".into()],
                    risk: Risk::Routine,
                    needs: Needs::default(),
                })
                .collect(),
        },
    )?;
    let task = owner.view(&project)?.tasks.keys().next().unwrap().clone();
    let question = "Private schedule question";
    owner.append(
        &project,
        Action::Question {
            task: task.clone(),
            round: 0,
            text: question.into(),
        },
    )?;
    let sync = || {
        peer.ingest(
            &project,
            &owner.records(&project, &owner.record_ids(&project)?)?,
        )
    };
    sync()?;
    let rt = Runtime::new(peer.clone(), root.path().into(), None)?;
    let report = rt.recap(None, false, None, None)?;
    assert_eq!(report["attention"], 1);
    assert_eq!(report["items"][0]["phase"], "guidance");
    assert_eq!(report["items"][0]["task"], task);
    assert!(!report.to_string().contains(question));
    rt.recap(None, false, None, report["revision"].as_str())?;
    let reader = Runtime::new(owner.clone(), root.path().into(), None)?;
    assert_eq!(reader.recap(None, false, None, None)?["changed"], 1);
    assert_eq!(rt.recap(None, false, None, None)?["attention"], 1);
    owner.append(
        &project,
        Action::Answer {
            task: task.clone(),
            round: 0,
            question: question.into(),
            text: "Prefer the platform order already in use".into(),
        },
    )?;
    sync()?;
    let resolved = rt.recap(None, false, None, None)?;
    assert_eq!(resolved["attention"], 0);
    assert_eq!(resolved["items"][0]["counts"]["reopened"], 1);
    owner.revoke(&project, &peer.identity().id())?;
    peer.update(&project, &owner.charter(&project)?)?;
    assert_eq!(rt.recap(None, false, None, None)?["projects"], 0);
    assert!(rt.recap(Some(&project), false, None, None).is_err());
    assert!(
        rt.recap(None, false, None, resolved["revision"].as_str())
            .is_err()
    );
    Ok(())
}

fn awaiting_checks(risk: Risk) -> Result<(tempfile::TempDir, Arc<Runtime>, Id, Id)> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("db"), Identity::generate())?;
    let p = db.create(crate::tests::project())?;
    let author = prompts::agent(
        &crate::tests::local(&p, &["implement", "draft"]),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Default::default(),
        },
    )?;
    let agent = author.id();
    for event in [
        Action::Profile { agent: author },
        goal(2, 1),
        Action::Plan {
            objective: "station2".into(),
            revision: 1,
            tasks: vec![Work {
                key: "route".into(),
                title: "Check station signs".into(),
                domain: "docs".into(),
                criteria: vec!["Preserve existing timetables".into()],
                risk,
                depends: vec![],
                needs: Needs::default(),
            }],
        },
        Action::Claim {
            basis: None,
            task: task_id("station2", 1, "route"),
            agent,
            attempt: "first".into(),
            until: now() + 120,
            score: 80,
        },
        Action::Start {
            attempt: "first".into(),
        },
        Action::Submit {
            attempt: "first".into(),
            artifact: digest("draft"),
            changes: Default::default(),
            usage: Default::default(),
            coauthors: Default::default(),
            rebased_from: None,
        },
    ] {
        db.append(&p, event)?;
    }
    let view = db.view(&p)?;
    let candidate = view.attempts["first"].result.clone().unwrap();
    let rt = Runtime::new(db, root.path().into(), None)?;
    rt.state
        .lock()
        .settings
        .projects
        .insert(p.clone(), Assignment::new(view.spec).with_validation());
    Ok((root, rt, p, candidate))
}

#[test]
fn local_validation_permission_changes_reappear_without_touching_signed_work() -> Result<()> {
    let (_root, rt, p, candidate) = awaiting_checks(Risk::Routine)?;
    let before = rt.db.record_ids(&p)?;
    // No guest or active worker. Temporary idleness alone needs no new grant.
    let first = rt.recap(Some(&p), false, None, None)?;
    assert_eq!(first["items"][0]["phase"], "validating");
    assert_eq!(first["attention"], 0);
    rt.recap(Some(&p), false, None, first["revision"].as_str())?;
    rt.state
        .lock()
        .settings
        .projects
        .get_mut(&p)
        .unwrap()
        .validation = false;
    let blocked = rt.recap(Some(&p), false, None, None)?;
    assert_eq!(blocked["attention"], 1);
    assert_eq!(blocked["changed"], 1);
    assert_eq!(blocked["items"][0]["phase"], "validator_shortage");
    assert_eq!(blocked["items"][0]["candidate"], candidate);
    assert!(blocked["items"][0]["review"].is_null());
    {
        let mut state = rt.state.lock();
        let assignment = state.settings.projects.get_mut(&p).unwrap();
        assignment.validation = true;
        assignment.spec.vision = "Previously authorized specification".into();
    }
    assert_eq!(rt.recap(Some(&p), false, None, None)?["attention"], 1);
    rt.recap(Some(&p), false, None, blocked["revision"].as_str())?;
    rt.state.lock().settings.projects.insert(
        p.clone(),
        Assignment::new(rt.db.view(&p)?.spec).with_validation(),
    );
    let restored = rt.recap(Some(&p), false, None, None)?;
    assert_eq!(restored["attention"], 0);
    assert_eq!(restored["changed"], 1);
    assert_eq!(restored["items"][0]["phase"], "validating");
    assert_eq!(rt.db.record_ids(&p)?, before);
    Ok(())
}

// Vary just the authorized projection. These tests never enable dispatch.
fn selected(rt: &Runtime, view: &View, policy: &Policy) -> (Phase, Option<Id>) {
    let at = now();
    let settings = rt.settings();
    let task = view.tasks.values().next().unwrap();
    let authority = Authority {
        db: &rt.db,
        policy,
        at,
        node: &policy.owner,
        settings: &settings,
        running_reviews: &BTreeSet::new(),
        delayed: &BTreeSet::new(),
        local_validation: true,
        publisher_hold: false,
        holds: ReviewHolds::default(),
        screening: rt.review_restrictions(view, &settings),
    };
    next(
        view,
        task,
        view.state(task, at),
        &mut Counts::default(),
        &authority,
    )
}

fn add_validator(policy: &mut Policy) -> Id {
    let device = Identity::generate().device();
    let id = device.id.clone();
    policy.grants.insert(
        id.clone(),
        Grant {
            device,
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
    );
    id
}

#[test]
fn public_routine_validation_requires_a_separate_authorized_operator() -> Result<()> {
    let (_root, rt, p, _) = awaiting_checks(Risk::Routine)?;
    let view = rt.db.view(&p)?;
    let mut policy = rt.db.charter(&p)?.current().clone();
    let peer = add_validator(&mut policy);
    let group = digest("another operator");
    policy.public_reviews = Some(ReviewRoster {
        operators: Map::from([(policy.owner.clone(), digest("author"))]),
        excluded: BTreeSet::new(),
    });
    let phase = |policy: &Policy| selected(&rt, &view, policy).0;
    assert_eq!(phase(&policy), Phase::ValidatorShortage);
    policy
        .public_reviews
        .as_mut()
        .unwrap()
        .operators
        .insert(peer.clone(), digest("author"));
    assert_eq!(phase(&policy), Phase::ValidatorShortage);
    let roster = policy.public_reviews.as_mut().unwrap();
    roster.operators.insert(peer.clone(), group.clone());
    roster.excluded.insert(group);
    assert_eq!(phase(&policy), Phase::ValidatorShortage);
    policy.public_reviews.as_mut().unwrap().excluded.clear();
    // No heartbeat or synchronized peer profile. Its authorization is still valid.
    assert_eq!(phase(&policy), Phase::Validating);
    policy.grants.get_mut(&peer).unwrap().trusted = false;
    assert_eq!(phase(&policy), Phase::ValidatorShortage);
    let grant = policy.grants.get_mut(&peer).unwrap();
    grant.trusted = true;
    grant.expires = 1;
    assert_eq!(phase(&policy), Phase::ValidatorShortage);
    let grant = policy.grants.get_mut(&peer).unwrap();
    grant.expires = 0;
    grant.role = Role::Contributor;
    assert_eq!(phase(&policy), Phase::ValidatorShortage);
    Ok(())
}

#[test]
fn parallel_candidates_can_still_advance_around_a_validation_or_review_shortage() -> Result<()> {
    let (_root, rt, p, id) = awaiting_checks(Risk::High)?;
    let report = rt.recap(Some(&p), false, None, None)?;
    assert_eq!(report["attention"], 1);
    assert_eq!(report["items"][0]["phase"], "validator_shortage");
    let mut view = rt.db.view(&p)?;
    let mut policy = rt.db.charter(&p)?.current().clone();
    let peer = add_validator(&mut policy);
    let mut helper = view.agents.values().next().unwrap().clone();
    helper.node = peer.clone();
    let other = helper.id();
    view.agents.insert(other.clone(), helper);
    let mut parallel = view.candidates[&id].clone();
    parallel.id = "f".repeat(64);
    let second = parallel.id.clone();
    view.candidates.insert(second.clone(), parallel);
    view.candidates
        .get_mut(&id)
        .unwrap()
        .authors
        .insert(other.clone());
    assert_eq!(
        selected(&rt, &view, &policy),
        (Phase::Validating, Some(second.clone()))
    );
    let first = view.candidates.get_mut(&id).unwrap();
    first.authors.remove(&other);
    first.validator = Some(peer);
    first.checks.push(Finding {
        failure: None,
        check: "scope".into(),
        passed: true,
        proof: digest("test"),
    });
    assert_eq!(
        selected(&rt, &view, &policy),
        (Phase::Validating, Some(second.clone()))
    );
    view.candidates.get_mut(&second).unwrap().reopened = true;
    assert_eq!(
        selected(&rt, &view, &policy),
        (Phase::ReviewerShortage, Some(id))
    );
    Ok(())
}
