use super::*;

fn included(project: &str, name: &str, roles: &[&str]) -> Binding {
    Binding {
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
    let third = included(&a, "editor", &["review", "assist"]);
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
    let restricted = report(&b)?;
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
    assert_eq!(stale["general"]["independent"], 1);
    assert_eq!(stale["general"]["covered"], false);
    register(&db, &a, &rt.settings().projects[&a], &third)?;
    let updated = report(&a)?;
    assert_eq!(updated["pending"], 0);
    assert_eq!(updated["general"]["independent"], 1);
    assert_eq!(updated["general"]["assistants"], 1);
    // Generic configuration cannot replace the machine's separate license grant.
    rt.set_licenses(
        None,
        rt.settings().license_revision(),
        ModelLicenses([ModelLicense::Mit].into()),
    )
    .await?;
    assert_eq!(report(&a)?["restricted"], 1);
    assert_eq!(report(&a)?["general"]["planners"], 0);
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
    let bindings = [
        local(&p, &["draft", "assist", "plan"]),
        included(&p, "first", &["review"]),
        included(&p, "second", &["review"]),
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
    for role in ["authors", "reviewers", "assistants"] {
        assert_eq!(unknown["general"][role], 0);
    }
    assert_eq!(
        rotate(vec![vec![me], vec![peer.id()]], vec![])?["validation"],
        true
    );
    assert_eq!(rt.dashboard(Some(&p))?["validation"], true);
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
    let setup = Assignment::new(spec);
    let worker = included(&p, "planner", &["plan"]);
    register(&db, &p, &setup, &worker)?;
    rt.configure(Settings {
        projects: Map::from([(p.clone(), setup)]),
        bindings: Map::from([(worker.id.clone(), worker)]),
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
    assert_eq!(data["projects"][0]["coverage"]["unfunded"], 1);
    assert_eq!(data["projects"][0]["coverage"]["directed"]["agents"], 0);
    assert_eq!(db.allowance("shared")?, blocked);
    Ok(())
}
