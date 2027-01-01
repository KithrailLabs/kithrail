use super::*;

pub(super) fn included(project: &str, name: &str, roles: &[&str]) -> Binding {
    Binding {
        generation: None,
        id: name.into(),
        model: name.into(),
        family: "test".into(),
        endpoint: Endpoint::Codex {
            executable: "/test-only".into(),
            home: "/test-only".into(),
        },
        payment: Payment::Included {
            account: "shared".into(),
            overages_disabled: true,
            expires: now() + 3600,
        },
        ..local(project, roles)
    }
}

// A shared account has one grant and expiry even across a wall-clock tick.
pub(super) fn sibling(first: &Binding, model: &str) -> Binding {
    Binding {
        id: model.into(),
        model: model.into(),
        ..first.clone()
    }
}

#[tokio::test]
async fn stale_setup_cannot_resume_a_stopped_device_or_replace_new_limits() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.db"), Identity::generate())?;
    let mut first = project();
    first.allowed_providers.insert("codex".into());
    let a = db.create(first.clone())?;
    let second = project();
    let b = db.create(second.clone())?;
    let assignment = Assignment::new(first);
    let binding = included(&a, "included", &["review", "implement"]);
    register(&db, &a, &assignment, &binding)?;
    db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 100,
            ..Default::default()
        },
    )?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    rt.configure(Settings {
        contribution: enabled(),
        projects: Map::from([(a, assignment)]),
        bindings: Map::from([(binding.id.clone(), binding)]),
        ..Default::default()
    })?;
    let original = rt.settings().limits_hash();
    let allowance = serde_json::to_value(db.allowances()?)?;
    rt.stop_local()?;
    let stopped = rt.settings();
    let stopped_digest = digest(&stopped);
    assert!(!stopped.contribution.enabled && !stopped.projects.contains_key(&b));

    // The three forms share one device policy, including across projects.
    // None of these requests should reach an installer or model adapter.
    let request = |op: &str, expected: &str| -> Result<Control> {
        let mut args = json!({
            "op": op, "project": b, "validation": true, "approved_spec": digest(&second),
            "expected_limits": expected
        });
        if op == "setup_team" {
            args["team"] = json!([{}]);
        }
        Ok(serde_json::from_value(args)?)
    };
    for op in ["setup_environment", "setup_local", "setup_team"] {
        let err = rt.control(request(op, &original)?).await.unwrap_err();
        assert!(err.to_string().contains("limits changed"), "{op}: {err}");
        assert_eq!(digest(&rt.settings()), stopped_digest);
    }
    let mut newer = stopped.contribution.clone();
    newer.idle_seconds = 900;
    rt.contribution(newer, None, Some(stopped.limits_hash()))?;
    let changed = rt.settings();
    let stale = request("setup_environment", &stopped.limits_hash())?;
    let err = rt.control(stale).await.unwrap_err();
    assert!(err.to_string().contains("limits changed"), "{err}");
    assert_eq!(digest(&rt.settings()), digest(&changed));
    assert_eq!(serde_json::to_value(db.allowances()?)?, allowance);
    assert!(rt.state.lock().jobs.is_empty());

    // Current forms and old CLI payloads still reach scope validation.
    for expected in [Some(changed.limits_hash()), None] {
        let mut args = json!({
            "op": "setup_environment", "project": b, "validation": true,
            "approved_spec": "obsolete"
        });
        if let Some(hash) = expected {
            args["expected_limits"] = json!(hash);
        }
        let err = rt.control(serde_json::from_value(args)?).await.unwrap_err();
        assert!(err.to_string().contains("project changed"), "{err}");
    }
    assert_eq!(digest(&rt.settings()), digest(&changed));
    rt.stop.cancel();
    Ok(())
}

#[tokio::test]
async fn idle_benchmarks_never_spend_an_included_allowance() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("d"), Identity::generate())?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let p = db.create(spec.clone())?;
    let assignment = Assignment::new(spec);
    let binding = included(&p, "included", &["review", "implement"]);
    register(&db, &p, &assignment, &binding)?;
    db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 100,
            ..Default::default()
        },
    )?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    rt.configure(Settings {
        contribution: Contribution {
            idle_benchmarks: 24,
            ..enabled()
        },
        projects: Map::from([(p.clone(), assignment)]),
        bindings: Map::from([(binding.id.clone(), binding)]),
        ..Default::default()
    })?;
    rt.state.lock().health = Health {
        cores: 4,
        total_mib: 16000,
        free_mib: 10000,
        on_ac: Some(true),
        ..Default::default()
    };
    let before = serde_json::to_value(db.allowances()?)?;
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    assert_eq!(rt.idle_test_status(24, now())?["starts"], 0);
    assert_eq!(serde_json::to_value(db.allowances()?)?, before);
    rt.stop.cancel();
    Ok(())
}

pub(super) fn register(
    db: &Store,
    project: &str,
    assignment: &Assignment,
    b: &Binding,
) -> Result<()> {
    let agent = prompts::agent(
        &assignment.scoped(b),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    db.append(project, Action::Profile { agent })?;
    Ok(())
}

#[tokio::test]
async fn existing_local_workers_gain_ordinary_work_only_in_the_reviewed_scope() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.db"), Identity::generate())?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let a = db.create(spec.clone())?;
    let b = db.create(project())?;
    let mut worker = local(&a, &["classify"]);
    worker.projects.insert(b.clone());
    let cloud = included(&a, "example", &["assist"]);
    let mut settings = Settings {
        vm: Some(Config {
            image: "/fixture".into(),
            helper: "/fixture".into(),
            scratch: "/fixture".into(),
            limits: Limits::default(),
            diagnostics: false,
        }),
        bindings: Map::from([
            (worker.id.clone(), worker.clone()),
            (cloud.id.clone(), cloud.clone()),
        ]),
        projects: Map::from([
            (a.clone(), Assignment::new(spec)),
            (b.clone(), Assignment::new(project())),
        ]),
        ..Default::default()
    };
    let v = db.view(&a)?;
    let mut stale = v.clone();
    stale.spec.vision.push_str(" changed");
    assert!(settings.match_existing_local(&stale, true).is_err());
    settings.contribution.enabled = true;
    assert!(settings.match_existing_local(&v, true).is_err());
    settings.contribution.enabled = false;
    let other = settings.projects[&b].scoped(&worker).skills;
    settings.match_existing_local(&v, true)?;
    let assigned = &settings.bindings[&worker.id];
    let access = settings.projects[&a].scoped(assigned);
    for op in ["plan", "classify", "implement", "draft", "assist", "review"] {
        assert!(access.skills.contains(op));
    }
    for op in ["publish", "discover", "visual", "validate"] {
        assert!(!access.skills.contains(op));
    }
    assert_eq!(settings.projects[&b].scoped(assigned).skills, other);
    assert_eq!(digest(&settings.bindings[&cloud.id]), digest(&cloud));
    assert!(!settings.contribution.enabled && !settings.projects[&a].discover);
    settings.match_existing_local(&v, false)?;
    assert!(
        !settings.projects[&a]
            .scoped(&settings.bindings[&worker.id])
            .skills
            .contains("review")
    );
    Ok(())
}

#[tokio::test]
async fn setup_counts_only_distinct_registered_and_authorized_roles_per_project() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let a = db.create(spec.clone())?;
    let b = db.create(project())?;
    let mut writer = local(&a, &["draft", "review", "classify", "plan"]);
    writer.projects.insert(b.clone());
    let second = included(&a, "reader", &["review", "visual"]);
    let mut third = included(&a, "editor", &["review", "assist"]);
    third.payment = second.payment.clone();
    let setup = Assignment::new(spec).with_validation();
    let mut other = Assignment::new(project());
    other
        .grants
        .insert(writer.id.clone(), ["classify".into()].into());
    let routes = [writer.clone(), second.clone(), third.clone()];
    let settings = Settings {
        projects: Map::from([(a.clone(), setup.clone()), (b.clone(), other.clone())]),
        bindings: routes.iter().map(|r| (r.id.clone(), r.clone())).collect(),
        ..Default::default()
    };
    db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 100,
            ..Default::default()
        },
    )?;
    rt.configure(settings)?;
    let report = |project: &str| -> Result<Value> {
        let data = rt.dashboard(Some(&a))?;
        let row = data["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == project)
            .unwrap();
        Ok(row["coverage"].clone())
    };
    assert_eq!(report(&a)?["pending"], 3);
    register(&db, &a, &setup, &writer)?;
    register(&db, &b, &other, &writer)?;
    let one = report(&a)?;
    assert_eq!(one["general"]["authors"], 1);
    assert_eq!(one["general"]["planners"], 1);
    assert_eq!(one["general"]["independent"], 0);
    assert_eq!(one["general"]["covered"], false);
    register(&db, &a, &setup, &second)?;
    assert_eq!(report(&a)?["general"]["independent"], 1);
    register(&db, &a, &setup, &third)?;
    let ready = report(&a)?;
    assert_eq!(ready["validation"], true);
    assert_eq!(ready["general"]["independent"], 2);
    assert_eq!(ready["general"]["covered"], true);
    assert_eq!(ready["general"]["visual"], 1);
    assert_eq!(ready["general"]["assistants"], 1);
    // Both independent reviewers depend on the same hosted allowance.
    // The local author cannot count as an independent reviewer.
    assert_eq!(ready["local_models"], one["general"]);
    assert_eq!(ready["local_models"]["reviewers"], 1);
    assert_eq!(ready["review_test_needed"], 0);
    assert_eq!(rt.dashboard(Some(&a))?["missing"], json!([]));
    assert_eq!(
        rt.dashboard(Some(&b))?["missing"],
        json!(["plan", "implement", "review", "assist"])
    );
    let require_pass = |required: bool| -> Result<()> {
        let current = rt.dashboard(Some(&a))?;
        let expected = current["model_trials"]["retest"]["expected"]
            .as_str()
            .unwrap();
        rt.change_retest(
            &a,
            expected,
            serde_json::from_value(json!({"action":"require_review_test","required":required}))?,
        )?;
        Ok(())
    };
    require_pass(true)?;
    let screened = report(&a)?;
    assert_eq!(screened["review_test_needed"], 1);
    assert_eq!(screened["local_models"]["authors"], 1);
    assert_eq!(screened["local_models"]["reviewers"], 0);
    for kind in ["general", "directed"] {
        assert_eq!(screened[kind]["authors"], 1);
        assert_eq!(screened[kind]["reviewers"], 2);
        assert_eq!(screened[kind]["independent"], 2);
        assert_eq!(screened[kind]["covered"], true);
    }
    assert_eq!(report(&b)?["review_test_needed"], 0);
    require_pass(false)?;
    assert_eq!(report(&a)?, ready);
    let restricted = report(&b)?;
    assert_eq!(restricted["local_models"], restricted["general"]);
    assert_eq!(restricted["general"]["agents"], 1);
    assert_eq!(restricted["general"]["authors"], 0);
    assert_eq!(restricted["general"]["reviewers"], 0);
    assert_eq!(restricted["validation"], false);
    rt.state
        .lock()
        .retry
        .insert("provider/reader".into(), now() + 60);
    let delay = report(&a)?;
    assert_eq!(delay["delayed"], 1);
    assert_eq!(delay["general"]["covered"], false);
    rt.state.lock().retry.clear();
    let mut settings = rt.settings();
    settings
        .projects
        .get_mut(&a)
        .unwrap()
        .grants
        .insert(third.id.clone(), ["assist".into()].into());
    rt.configure(settings)?;
    let stale = report(&a)?;
    assert_eq!(stale["pending"], 1);
    assert_eq!(rt.dashboard(Some(&a))?["missing"], json!(["assist"]));
    assert_eq!(stale["general"]["independent"], 1);
    assert_eq!(stale["general"]["covered"], false);
    register(&db, &a, &rt.settings().projects[&a], &third)?;
    let updated = report(&a)?;
    assert_eq!(updated["pending"], 0);
    assert_eq!(updated["general"]["independent"], 1);
    assert_eq!(updated["general"]["assistants"], 1);
    assert_eq!(rt.dashboard(Some(&a))?["missing"], json!([]));
    // Generic configuration cannot replace the machine's separate license grant.
    rt.set_licenses(
        None,
        rt.settings().license_revision(),
        ModelLicenses([ModelLicense::Mit].into()),
    )
    .await?;
    assert_eq!(report(&a)?["restricted"], 1);
    assert_eq!(report(&a)?["general"]["planners"], 0);
    assert_eq!(report(&a)?["local_models"]["agents"], 0);
    Ok(())
}

#[tokio::test]
async fn local_model_coverage_tracks_reviewer_delay_even_when_hosted_coverage_holds() -> Result<()>
{
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let p = db.create(spec.clone())?;
    let setup = Assignment::new(spec).with_validation();
    let bindings = [
        local(&p, &["draft", "plan", "review"]),
        included(&p, "hosted", &["review"]),
    ];
    for b in &bindings {
        register(&db, &p, &setup, b)?;
    }
    db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 100,
            ..Default::default()
        },
    )?;
    rt.configure(Settings {
        projects: Map::from([(p.clone(), setup)]),
        bindings: bindings.into_iter().map(|b| (b.id.clone(), b)).collect(),
        ..Default::default()
    })?;
    allocation::register_panel(&rt, &p)?;
    let coverage =
        || -> Result<Value> { Ok(rt.dashboard(Some(&p))?["projects"][0]["coverage"].clone()) };
    let ready = coverage()?;
    assert_eq!(ready["local_models"]["agents"], 3);
    assert_eq!(ready["local_models"]["independent"], 2);
    assert_eq!(ready["local_models"]["covered"], true);
    let key = "provider/qwen3-4b-q4";
    rt.state.lock().retry.insert(key.into(), now() + 60);
    let delayed = coverage()?;
    assert_eq!(delayed["general"]["covered"], true);
    assert_eq!(delayed["local_models"]["independent"], 1);
    assert_eq!(delayed["local_models"]["covered"], false);
    rt.state.lock().retry.insert(key.into(), now());
    assert_eq!(coverage()?, ready);
    Ok(())
}

#[tokio::test]
async fn signing_an_operator_roster_updates_coverage_across_policy_changes() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let p = db.create(spec.clone())?;
    let setup = Assignment::new(spec).with_validation();
    let me = db.identity().id();
    let peer = Identity::generate();
    db.invite(
        &p,
        Grant {
            device: peer.device(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    let first = included(&p, "first", &["review"]);
    let second = sibling(&first, "second");
    let bindings = [local(&p, &["draft", "assist", "plan"]), first, second];
    for b in &bindings {
        register(&db, &p, &setup, b)?;
    }
    db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 100,
            ..Default::default()
        },
    )?;
    rt.configure(Settings {
        projects: Map::from([(p.clone(), setup)]),
        bindings: bindings.into_iter().map(|b| (b.id.clone(), b)).collect(),
        ..Default::default()
    })?;
    let coverage =
        || -> Result<Value> { Ok(rt.dashboard(Some(&p))?["projects"][0]["coverage"].clone()) };
    assert_eq!(coverage()?["general"]["covered"], true);
    db.append(&p, Action::Pause { paused: true })?;
    let rotate = |groups: Vec<Vec<Id>>, exclude: Vec<Id>| -> Result<Value> {
        let request = || ReviewGroups::Independent {
            groups: groups.clone(),
            exclude: exclude.clone(),
        };
        let preview = rt.review_groups(&p, Some(request()), None)?;
        let approval = preview["approval"].as_str().unwrap().to_owned();
        rt.review_groups(&p, Some(request()), Some(approval))?;
        coverage()
    };
    let group = vec![vec![me.clone(), peer.id()]];
    let shared = rotate(group.clone(), vec![])?;
    assert_eq!(shared["operator_reviews"], true);
    assert_eq!(shared["operator_missing"], false);
    assert_eq!(shared["validation"], true);
    for kind in ["directed", "general"] {
        assert_eq!(shared[kind]["authors"], 1);
        assert_eq!(shared[kind]["reviewers"], 2);
        assert_eq!(shared[kind]["independent"], 0);
        assert_eq!(shared[kind]["covered"], false);
    }
    let conflicted = rotate(group, vec![peer.id()])?;
    assert_eq!(conflicted["validation"], false);
    assert_eq!(rt.dashboard(Some(&p))?["validation"], false);
    assert!(rt.settings().projects[&p].validation);
    let setup = rt
        .control(Control::SetupEnvironment {
            expected_limits: None,
            project: p.clone(),
            approved_spec: digest(&db.view(&p)?.spec),
            validation: true,
            while_active: None,
            roots: Default::default(),
            replicated: false,
        })
        .await
        .unwrap_err();
    assert!(setup.to_string().contains("eligible operator"));
    let mut unrelated = rt.settings();
    unrelated.max_tokens = 2048;
    rt.configure(unrelated)?;
    assert_eq!(rt.dashboard(Some(&p))?["validation"], false);
    assert_eq!(conflicted["general"]["reviewers"], 0);
    assert_eq!(conflicted["general"]["authors"], 1);
    let unknown = rotate(vec![vec![peer.id()]], vec![])?;
    assert_eq!(unknown["operator_missing"], true);
    assert_eq!(unknown["general"]["planners"], 1);
    assert_eq!(unknown["local_models"]["planners"], 1);
    for role in ["authors", "reviewers", "assistants"] {
        assert_eq!(unknown["general"][role], 0);
        assert_eq!(unknown["local_models"][role], 0);
    }
    assert_eq!(
        rotate(vec![vec![me], vec![peer.id()]], vec![])?["validation"],
        true
    );
    assert_eq!(rt.dashboard(Some(&p))?["validation"], true);
    Ok(())
}

#[tokio::test]
async fn idle_suggestion_identifies_only_its_own_unconfirmed_call() -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let path = home.path().join("node.db");
    let open = || Runtime::new(Store::open(&path, who.clone())?, home.path().into(), None);
    let rt = open()?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let a = rt.db.create(spec.clone())?;
    let b = rt.db.create(spec.clone())?;
    let mut setup = Assignment::new(spec);
    setup.discover = true;
    let mut first = included(&a, "first", &["discover", "assist"]);
    first.projects.insert(b.clone());
    let other = sibling(&first, "other");
    for p in [&a, &b] {
        register(&rt.db, p, &setup, &first)?;
        register(&rt.db, p, &setup, &other)?;
    }
    rt.db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 8,
            ..Default::default()
        },
    )?;
    rt.configure(Settings {
        projects: Map::from([(a.clone(), setup.clone()), (b.clone(), setup)]),
        bindings: Map::from([(first.id.clone(), first.clone()), (other.id.clone(), other)]),
        ..Default::default()
    })?;
    let charge = kithrail_store::Exposure {
        units: 1,
        micros: 0,
    };
    let reservation = id();
    let basis = rt.db.view(&a)?.maintenance_basis(now()).unwrap();
    // Even on the same account and project, an older opportunity has its
    // own reservation and must never be attributed to the current one.
    let previous = id();
    rt.db.reserve_for(
        "shared",
        previous.clone(),
        charge.clone(),
        false,
        workflow::discovery_scope(&first, &a, "earlier-direction"),
    )?;
    assert!(rt.dashboard(Some(&a))?["maintenance"]["subscription_hold"].is_null());
    let held = rt.db.reserve_for(
        "shared",
        reservation.clone(),
        charge.clone(),
        false,
        workflow::discovery_scope(&first, &a, &basis),
    )?;
    // An in-flight request and an unrelated project on the very same
    // subscription must never ask for manual reconciliation.
    rt.state
        .lock()
        .inflight
        .insert(reservation.clone(), format!("{a}/discover"));
    assert!(rt.dashboard(Some(&a))?["maintenance"]["subscription_hold"].is_null());
    drop(rt);

    let rt = open()?;
    let before = rt.db.record_ids(&a)?;
    let status = rt
        .control(Control::MaintenanceStatus { project: a.clone() })
        .await?;
    let hold = &status["subscription_hold"];
    assert_eq!(hold["reservations"], json!({"shared":reservation}));
    assert!(hold["reason"].as_str().unwrap().contains("Account history"));
    assert_eq!(status["attempted"], false);
    assert_eq!(status["alternate"], false);
    assert_eq!(
        &rt.dashboard(Some(&a))?["maintenance"]["subscription_hold"],
        hold
    );
    assert!(rt.dashboard(Some(&b))?["maintenance"]["subscription_hold"].is_null());
    let mut settings = rt.settings();
    settings.projects.get_mut(&a).unwrap().discover = false;
    rt.configure(settings)?;
    assert!(rt.dashboard(Some(&a))?["maintenance"]["subscription_hold"].is_null());
    assert_eq!(rt.db.allowance("shared")?, held);
    assert_eq!(rt.db.record_ids(&a)?, before);

    let mut settings = rt.settings();
    settings.projects.get_mut(&a).unwrap().discover = true;
    rt.configure(settings)?;
    assert_eq!(
        &rt.dashboard(Some(&a))?["maintenance"]["subscription_hold"],
        hold
    );
    let settled = rt.db.settle("shared", &reservation, &charge)?;
    assert_eq!((settled.spent, settled.billed_micros), (1, 0));
    assert_eq!(settled.outstanding, Map::from([(previous, charge)]));
    assert!(rt.maintenance_status(&rt.db.view(&a)?)?["subscription_hold"].is_null());
    Ok(())
}

#[tokio::test]
async fn checking_the_reserved_allowance_never_spends_or_releases_it() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let p = db.create(spec.clone())?;
    let mut setup = Assignment::new(spec);
    setup.discover = true;
    let worker = included(&p, "planner", &["plan", "assist", "discover"]);
    let helper = sibling(&worker, "helper");
    setup
        .grants
        .insert(helper.id.clone(), ["assist".into()].into());
    register(&db, &p, &setup, &worker)?;
    register(&db, &p, &setup, &helper)?;
    rt.configure(Settings {
        projects: Map::from([(p.clone(), setup)]),
        bindings: Map::from([(worker.id.clone(), worker), (helper.id.clone(), helper)]),
        ..Default::default()
    })?;
    let policy = db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 100,
            spent: 80,
            ..Default::default()
        },
    )?;
    for _ in 0..2 {
        let data = rt.dashboard(Some(&p))?;
        assert_eq!(data["bindings"][0]["budget"], false);
        assert_eq!(data["bindings"][0]["directed_budget"], true);
        let coverage = &data["projects"][0]["coverage"];
        assert_eq!(coverage["general"]["planners"], 0);
        assert_eq!(coverage["directed"]["planners"], 1);
        assert_eq!(coverage["directed"]["agents"], 1);
        assert_eq!(coverage["unfunded"], 1);
        for kind in ["general", "directed"] {
            assert_eq!(coverage[kind]["assistants"], 0);
            assert_eq!(coverage[kind]["discovery"], 0);
        }
        assert_eq!(
            data["missing"],
            json!(["classify", "implement", "review", "assist"])
        );
    }
    assert_eq!(db.allowance("shared")?, policy);
    let blocked = db.reserve(
        "shared",
        id(),
        kithrail_store::Exposure {
            units: 15,
            micros: 0,
        },
        true,
    )?;
    let data = rt.dashboard(Some(&p))?;
    assert_eq!(data["bindings"][0]["directed_budget"], false);
    assert_eq!(data["projects"][0]["coverage"]["unfunded"], 2);
    assert_eq!(data["projects"][0]["coverage"]["directed"]["agents"], 0);
    assert_eq!(db.allowance("shared")?, blocked);

    // One ordinary call is now available. Both models can offer assistance,
    // but only the planner may suggest work. Keep the original hold intact.
    let restored = db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 120,
            ..Default::default()
        },
    )?;
    assert_eq!(restored.outstanding, blocked.outstanding);
    assert_eq!(restored.available(now(), false).units, 1);
    for _ in 0..2 {
        let data = rt.dashboard(Some(&p))?;
        let coverage = &data["projects"][0]["coverage"];
        assert_eq!(coverage["unfunded"], 0);
        for kind in ["general", "directed"] {
            assert_eq!(coverage[kind]["planners"], 1);
            assert_eq!(coverage[kind]["assistants"], 2);
            assert_eq!(coverage[kind]["discovery"], 1);
        }
        assert_eq!(data["missing"], json!(["classify", "implement", "review"]));
    }
    assert_eq!(db.allowance("shared")?, restored);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IntroductionFault {
    Preflight,
    Timeout,
    InvalidOutput,
    InvalidProfile,
    InvalidName,
}

struct FailedIntroduction(Binding, IntroductionFault);

#[async_trait]
impl Provider for FailedIntroduction {
    fn binding(&self) -> &Binding {
        &self.0
    }

    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        match self.1 {
            IntroductionFault::Preflight => return unsent_preflight(&self.0, prompt, stream).await,
            IntroductionFault::Timeout => {
                stream(Update::Dispatched);
                bail!("provider timed out")
            }
            IntroductionFault::InvalidOutput => {
                stream(Update::Usage {
                    input: 42,
                    output: 50,
                });
                bail!(kithrail_providers::InvalidOutput)
            }
            IntroductionFault::InvalidProfile => stream(Update::Dispatched),
            // A returned completion is itself evidence of a call.
            IntroductionFault::InvalidName => {}
        }
        let fields = &prompt.schema.as_ref().unwrap()["properties"];
        assert_eq!(
            fields.get("avatar").is_some(),
            self.1 == IntroductionFault::InvalidProfile
        );
        // A single initial is a JSON string, but cannot become a full name.
        Scripted {
            binding: self.0.clone(),
            name: "A".into(),
        }
        .generate(prompt, token, stream)
        .await
    }
}

// Drive only profile introductions with scripted transports, including
// after reopening the encrypted profile.
async fn introduce(rt: &Arc<Runtime>, fault: Option<IntroductionFault>) -> Result<()> {
    let settings = rt.settings();
    let mut adapters = Map::new();
    for (id, binding) in settings.bindings {
        let script: Arc<dyn Provider> = if let Some(problem) = fault.filter(|_| id == "planner") {
            Arc::new(FailedIntroduction(binding, problem))
        } else {
            Arc::new(Scripted {
                name: binding.endpoint.kind().into(),
                binding,
            })
        };
        adapters.insert(id, script);
    }
    let limit = adapters.len() * settings.projects.len();
    rt.state.lock().adapters = adapters;
    rt.state.lock().health = volunteers::reading(600);
    for _ in 0..=limit {
        rt.dispatch()?;
        if rt.state.lock().jobs.is_empty() {
            return Ok(());
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            while !rt.state.lock().jobs.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await?;
    }
    bail!("unexpected repeat introduction")
}

#[tokio::test]
async fn unconfirmed_introduction_is_not_replayed_on_other_projects_or_restart() -> Result<()> {
    for fault in [
        IntroductionFault::Timeout,
        IntroductionFault::InvalidOutput,
        IntroductionFault::InvalidProfile,
        IntroductionFault::InvalidName,
        IntroductionFault::Preflight,
    ] {
        introduction_recovery(fault).await?;
    }
    Ok(())
}

async fn introduction_recovery(fault: IntroductionFault) -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let path = home.path().join("node.db");
    let open = || Runtime::new(Store::open(&path, who.clone())?, home.path().into(), None);
    let rt = open()?;
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let a = rt.db.create(spec.clone())?;
    let b = rt.db.create(spec.clone())?;
    let mut first = included(&a, "planner", &["plan"]);
    first.projects.insert(b.clone());
    let other = Binding {
        id: "sibling".into(),
        model: "other".into(),
        ..first.clone()
    };
    rt.db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 8,
            ..Default::default()
        },
    )?;
    rt.configure(Settings {
        contribution: enabled(),
        projects: Map::from([
            (a.clone(), Assignment::new(spec.clone())),
            (b.clone(), Assignment::new(spec)),
        ]),
        bindings: Map::from([(first.id.clone(), first), (other.id.clone(), other)]),
        ..Default::default()
    })?;
    let agent = workflow::identity(&who.id(), &rt.settings().bindings["planner"]);
    let key = workflow::profile_key(&agent);
    let mut legacy = None;
    if fault == IntroductionFault::InvalidName {
        let mut profile = prompts::connection_profile(&prompts::sample_profile("Old").to_string())?;
        profile.name = "Old".into();
        profile.avatar.hair = 4;
        rt.db.set_local(&key, &profile)?;
        legacy = Some(profile);
    }
    introduce(&rt, Some(fault)).await?;
    let sent = fault != IntroductionFault::Preflight;
    let held = rt.db.allowance("shared")?;
    assert_eq!(
        held.outstanding.len(),
        usize::from(sent),
        "only a request that reached the provider needs a shared hold"
    );
    assert_eq!(held.pending_work.len(), usize::from(sent));
    assert_eq!(held.spent, 1, "the other model can introduce itself once");
    assert_eq!(held.billed_micros, 0);
    assert_eq!(rt.db.local::<Profile>(&key)?, legacy);
    let usage = rt.db.account_usage("shared")?;
    assert_eq!(usage.tokens.calls, 1 + u64::from(sent));
    if sent && fault != IntroductionFault::Timeout {
        let model = usage.models.iter().find(|m| m.model == "planner").unwrap();
        let tokens = &model.tokens;
        assert_eq!(
            (tokens.input, tokens.output, tokens.unreported),
            (42, 50, 0)
        );
    }
    let failed: Vec<_> = [rt.db.generation_stats(&a)?, rt.db.generation_stats(&b)?]
        .into_iter()
        .flatten()
        .filter(|row| row.agent == agent)
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!((failed[0].calls, failed[0].failures), (1, 1));
    drop(rt);

    let rt = open()?;
    for p in [&a, &b] {
        let view = rt.db.view(p)?;
        assert_eq!(view.agents.len(), 1);
        assert_eq!(view.agents.values().next().unwrap().model, "other");
        // The same device introduction can stall both projects. The
        // sibling's registration and a preflight failure need no settlement.
        let status = rt.dashboard(Some(p))?;
        let holds = &status["subscription_holds"]["introductions"];
        assert_eq!(holds.as_object().unwrap().len(), usize::from(sent));
        if sent {
            let (id, _) = held.outstanding.first_key_value().unwrap();
            assert_eq!(holds["planner"]["reservations"], json!({"shared":id}));
            assert!(
                holds["planner"]["reason"]
                    .as_str()
                    .unwrap()
                    .contains("Account history")
            );
        }
    }
    if sent {
        introduce(&rt, None).await?;
        assert_eq!(rt.db.allowance("shared")?, held);
        assert_eq!(rt.db.account_usage("shared")?.tokens, usage.tokens);
        assert_eq!(rt.db.local::<Profile>(&key)?, legacy);
        let (reservation, charge) = held.outstanding.first_key_value().unwrap();
        assert_eq!((charge.units, charge.micros), (1, 0));
        if fault == IntroductionFault::Timeout {
            // A reservation also exists while a call is still in flight.
            // In that state there is nothing for the owner to reconcile.
            rt.state
                .lock()
                .inflight
                .insert(reservation.clone(), "test".into());
            assert_eq!(
                rt.dashboard(Some(&a))?["subscription_holds"]["introductions"],
                json!({})
            );
            rt.state.lock().inflight.remove(reservation);
        }
        if let Some(original) = &legacy {
            // A completed cached introduction can be reused without a
            // second charge, even before the owner reconciles the first.
            let mut complete = original.clone();
            complete.name = "Fixture Worker".into();
            rt.db.set_local(&key, &complete)?;
            assert_eq!(
                rt.dashboard(Some(&b))?["subscription_holds"]["introductions"],
                json!({})
            );
            rt.db.set_local(&key, original)?;
        }
        assert_eq!(rt.db.allowance("shared")?, held);
        rt.settle_account("shared", reservation, charge)?;
        for p in [&a, &b] {
            assert_eq!(
                rt.dashboard(Some(p))?["subscription_holds"]["introductions"],
                json!({})
            );
        }
    }
    introduce(&rt, None).await?;
    let ledger = rt.db.allowance("shared")?;
    let total = 2 + u64::from(sent);
    assert_eq!((ledger.spent, ledger.billed_micros), (total, 0));
    assert!(ledger.outstanding.is_empty() && ledger.pending_work.is_empty());
    assert_eq!(rt.db.account_usage("shared")?.tokens.calls, total);
    let agents = rt.db.view(&a)?.agents;
    assert_eq!(agents.len(), 2);
    assert_eq!(agents[&agent].profile.name, "codex Fixture");
    if let Some(mut expected) = legacy {
        expected.name = "codex Fixture".into();
        assert_eq!(agents[&agent].profile, expected);
    }
    assert_eq!(digest(&agents), digest(&rt.db.view(&b)?.agents));
    Ok(())
}

#[tokio::test]
async fn included_profiles_follow_project_scope_and_quota_across_restart() -> Result<()> {
    use kithrail_providers::{CLAUDE_PERSONAL, CodexStatus, LimitScope, LimitState, RateSignal};

    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let open = || {
        Runtime::new(
            Store::open(home.path().join("node.db"), who.clone())?,
            home.path().into(),
            None,
        )
    };
    let rt = open()?;
    let mut spec = project();
    spec.allowed_providers
        .extend(["codex", "claude", "cursor"].map(String::from));
    let private = rt.db.create(spec.clone())?;
    let shared = rt.db.create(spec.clone())?;
    let codex = included(&private, "planner", &["plan"]);
    let mut claude = included(&private, "claude-sonnet-4-6", &["plan"]);
    claude.endpoint = Endpoint::ClaudeCode {
        home: home.path().into(),
    };
    let mut cursor = included(&private, "composer-2.5", &["review"]);
    cursor.endpoint = Endpoint::Cursor {
        node: home.path().join("no-node"),
        adapter: home.path().join("no-adapter"),
    };
    let accounts = ["codex-included", CLAUDE_PERSONAL, "fixture-cursor"];
    let mut settings = Settings {
        contribution: enabled(),
        ..Default::default()
    };
    for p in [&private, &shared] {
        settings
            .projects
            .insert(p.clone(), Assignment::new(spec.clone()));
    }
    for (mut b, alias) in [codex, claude, cursor].into_iter().zip(accounts) {
        b.payment = Payment::Included {
            account: alias.into(),
            overages_disabled: true,
            expires: now() + 3600,
        };
        b.projects.insert(shared.clone());
        settings.bindings.insert(b.id.clone(), b);
        rt.db.configure_allowance(
            alias,
            kithrail_store::Allowance {
                capacity: 8,
                ..Default::default()
            },
        )?;
    }
    let mut worker = local(&private, &["classify", "implement"]);
    worker.projects.insert(shared.clone());
    settings.bindings.insert(worker.id.clone(), worker);
    rt.configure(settings)?;
    rt.db.invite(
        &shared,
        Grant {
            device: Identity::generate().device(),
            role: Role::Executor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;

    let window = |used| CodexStatus {
        authenticated: true,
        included: true,
        primary: Some(used),
        ..Default::default()
    };
    rt.observe_limits(accounts[0], &window(100))?;
    introduce(&rt, None).await?;
    let check = |rt: &Runtime, codex_ready: bool, claude_ready: bool| -> Result<()> {
        let data = rt.dashboard(Some(&shared))?;
        for (p, personal) in [(&private, true), (&shared, false)] {
            let view = rt.db.view(p)?;
            let registered = |kind: &str| view.agents.values().any(|a| a.provider == kind);
            assert!(registered("local") && registered("cursor"));
            assert_eq!(registered("claude"), personal);
            assert_eq!(registered("codex"), codex_ready);
            let row = data["projects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == *p)
                .unwrap();
            assert_eq!(row["coverage"]["restricted"], usize::from(!personal));
            // The free local classifier remains available over either quota hold.
            let planners = 1 + usize::from(codex_ready) + usize::from(personal && claude_ready);
            assert_eq!(row["coverage"]["general"]["planners"], planners);
            assert_eq!(row["coverage"]["local_models"]["agents"], 1);
            assert_eq!(row["coverage"]["local_models"]["planners"], 1);
            assert_eq!(row["coverage"]["local_models"]["reviewers"], 0);
            assert_eq!(row["coverage"]["local_models"]["covered"], false);
        }
        for (alias, calls) in accounts.into_iter().zip([u64::from(codex_ready), 1, 1]) {
            let ledger = rt.db.allowance(alias)?;
            assert_eq!(rt.db.account_usage(alias)?.tokens.calls, calls);
            assert_eq!(
                (ledger.spent, ledger.billed_micros, ledger.cap_micros),
                (calls, 0, 0)
            );
            assert!(ledger.outstanding.is_empty());
        }
        Ok(())
    };
    check(&rt, false, true)?;
    rt.observe_claude_limit(RateSignal {
        scope: LimitScope::FiveHour,
        state: LimitState::Rejected,
        used: None,
        resets_at: Some(now() + 3600),
    })?;
    drop(rt);

    let rt = open()?;
    introduce(&rt, None).await?;
    check(&rt, false, false)?;
    rt.observe_limits(accounts[0], &window(0))?;
    introduce(&rt, None).await?;
    check(&rt, true, false)?;

    // Dropping one service from the shared project must not require
    // withdrawing the account or the private project's model.
    let private_before = digest(&rt.db.view(&private)?);
    let allowance = digest(&rt.db.allowances()?);
    let expected = digest(&spec);
    spec.allowed_providers.remove("codex");
    rt.control(Control::UpdateProject {
        project: shared.clone(),
        expected,
        spec,
    })
    .await?;
    let enroll = || rt.enable_assignment(&shared, Default::default(), false);
    let error = enroll().unwrap_err();
    assert!(
        error.to_string().contains("detach PROJECT --binding"),
        "{error}"
    );
    assert!(rt.assigned(&rt.access(&shared)?).is_err());
    rt.detach(&shared, Some("planner"))?;
    enroll()?;
    rt.assigned(&rt.access(&shared)?)?;
    let settings = rt.settings();
    assert_eq!(
        settings.bindings["planner"].projects,
        [private.clone()].into()
    );
    assert_eq!(digest(&rt.db.view(&private)?), private_before);
    assert_eq!(digest(&rt.db.allowances()?), allowance);
    assert_eq!(rt.db.account_usage(accounts[0])?.tokens.calls, 1);
    Ok(())
}
