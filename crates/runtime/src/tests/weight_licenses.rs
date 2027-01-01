use super::*;

fn only(id: ModelLicense) -> ModelLicenses {
    ModelLicenses([id].into())
}

#[tokio::test]
async fn sealed_examples_keep_their_original_inputs_and_provider_scope() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = Store::open(tmp.path().join("node.db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), tmp.path().into(), None)?;
    for create in [
        Control::CreateExample,
        Control::CreateTeamExample {
            providers: ["claude".to_owned()].into(),
        },
    ] {
        let result = rt.control(create).await?;
        let p = result["project"].as_str().unwrap();
        let original = db.view(p)?;
        let expected = digest(&original.spec);
        let mut changed = original.spec.clone();
        changed.allowed_providers.insert("codex".into());
        let records = db.record_ids(p)?;
        for operation in [
            Control::UpdateProject {
                project: p.into(),
                expected: expected.clone(),
                spec: changed.clone(),
            },
            Control::SetModelLicenses {
                project: Some(p.into()),
                expected: expected.clone(),
                allowed: only(ModelLicense::Mit),
            },
        ] {
            let error = rt.control(operation).await.unwrap_err();
            assert!(error.to_string().contains("original snapshot"), "{error}");
        }
        rt.detach(p, None)?;
        let state = rt.dashboard(Some(p))?;
        assert_eq!(state["sealed_example"], true);
        assert_eq!(state["example"], false);
        assert!(rt.editable_spec(p, &expected).is_err());
        db.rebuild(p)?;
        assert_eq!(records, db.record_ids(p)?);
        assert_eq!(digest(&original), digest(&db.view(p)?));

        // A matching repository name and revision alone must never lock an
        // ordinary project. Only the complete signed exercise is fixed.
        let ordinary = db.create(original.spec)?;
        rt.control(Control::UpdateProject {
            project: ordinary.clone(),
            expected,
            spec: changed.clone(),
        })
        .await?;
        assert_eq!(db.view(&ordinary)?.spec, changed);
    }
    Ok(())
}

fn model_job(rt: &Runtime, p: &str) -> Result<Job> {
    let binding = local(p, &["classify"]);
    let spec = rt.db.view(p)?.spec;
    let options = Settings {
        contribution: enabled(),
        projects: Map::from([(p.to_owned(), Assignment::new(spec.clone()))]),
        bindings: Map::from([(binding.id.clone(), binding.clone())]),
        ..Default::default()
    };
    rt.configure(options)?;
    let mut state = rt.state.lock();
    state.health = Health {
        cores: 4,
        total_mib: 8192,
        free_mib: 6800,
        on_ac: Some(true),
        ..Default::default()
    };
    Ok(Job {
        key: format!("{p}/connect"),
        project: p.into(),
        agent: Some(workflow::identity(&rt.db.identity().id(), &binding)),
        task: None,
        spec: digest(&spec),
        epoch: rt.db.view(p)?.epoch,
        start: now(),
        op: Operation::Connect,
        token: CancellationToken::new(),
        provider: Some(state.adapters[&binding.id].clone()),
    })
}

#[tokio::test]
async fn restricting_this_computer_stops_cached_weights_and_survives_recovery() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("node.sqlite");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let project = db.create(project())?;
    let job = model_job(&rt, &project)?;
    let binding = job.provider.as_ref().unwrap().binding();
    let view = db.view(&project)?;
    let machine = rt.state.lock().health.clone();
    let authorized = || {
        workflow::capacity(&db, &view, &rt.settings(), &machine, binding, false, true).authorized
    };
    assert!(authorized());
    rt.permitted(&job, &view)?;
    let token = rt.state.lock().configuration.child_token();
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    let revision = rt.settings().license_revision();
    let policy = only(ModelLicense::Mit);
    let report = rt
        .set_licenses(None, revision.clone(), policy.clone())
        .await?;
    assert_eq!(report["effective"], json!(["MIT"]));
    assert!(
        report["blocked"][&binding.model]
            .as_str()
            .unwrap()
            .contains("Apache-2.0")
    );
    assert!(token.is_cancelled() && job.token.is_cancelled() && !authorized());
    let mut retry = job.clone();
    retry.token = CancellationToken::new();
    assert!(
        rt.permitted(&retry, &view)
            .unwrap_err()
            .to_string()
            .contains("This computer")
    );
    assert!(
        rt.set_licenses(None, revision, ModelLicenses::default())
            .await
            .is_err()
    );
    assert_ne!(
        db.view(&project)?.spec.allowed_model_licenses,
        Some(policy.clone())
    );
    rt.state.lock().jobs.clear();
    let mut settings = rt.settings();
    settings.allowed_model_licenses = ModelLicenses::default();
    rt.configure(settings)?;
    assert_eq!(rt.settings().allowed_model_licenses, policy);
    assert!(!authorized());
    let mut hosted = binding.clone();
    hosted.endpoint = Endpoint::Claude;
    rt.settings().check_binding(&hosted, &view.spec)?;
    drop(rt);
    assert_eq!(Store::read_model_licenses(&path, &who)?, policy);
    let restarted = Runtime::new(db.clone(), root.path().into(), None)?;
    assert_eq!(restarted.settings().allowed_model_licenses, policy);
    drop(restarted);
    db.prepare_restore()?;
    let restored = Runtime::new(db, root.path().into(), None)?;
    assert_eq!(restored.settings().allowed_model_licenses, policy);
    assert!(restored.settings().bindings.is_empty());
    Ok(())
}

#[tokio::test]
async fn shared_model_licenses_are_signed_and_intersect_with_node_authority() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = Store::open(tmp.path().join("node.db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), tmp.path().into(), None)?;
    let project = db.create(project())?;
    let job = model_job(&rt, &project)?;
    let b = job.provider.as_ref().unwrap().binding();
    let worker = prompts::agent(
        b,
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    assert_eq!(worker.weight_license, Some(ModelLicense::Apache2));
    db.append(
        &project,
        Action::Profile {
            agent: worker.clone(),
        },
    )?;
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    let before = digest(&db.view(&project)?.spec);
    let changed = rt
        .set_licenses(Some(&project), before.clone(), only(ModelLicense::Mit))
        .await?;
    assert!(job.token.is_cancelled());
    assert_eq!(changed["effective"], json!(["MIT"]));
    assert!(
        changed["blocked"][&b.model]
            .as_str()
            .unwrap()
            .contains("This project")
    );
    assert!(
        rt.set_licenses(Some(&project), before, ModelLicenses::default())
            .await
            .is_err()
    );
    assert!(
        db.append(
            &project,
            Action::Profile {
                agent: worker.clone()
            }
        )
        .is_err()
    );
    let mut forged = worker.clone();
    forged.weight_license = Some(ModelLicense::Mit);
    assert!(
        db.append(&project, Action::Profile { agent: forged })
            .is_err()
    );
    let mut legacy = worker.clone();
    legacy.weight_license = None;
    legacy.model = kithrail_core::id();
    assert!(
        db.append(&project, Action::Profile { agent: legacy })
            .is_err()
    );
    db.rebuild(&project)?;
    let active = db.view(&project)?;
    assert_eq!(active.agents[&worker.id()], worker);
    let mut missing_list = active.spec.clone();
    missing_list.allowed_model_licenses = None;
    assert!(
        db.append(
            &project,
            Action::Project {
                spec: Box::new(missing_list),
                previous: Some(digest(&active.spec))
            }
        )
        .is_err()
    );
    let mut withdrawn = worker.clone();
    withdrawn.capabilities.clear();
    db.append(&project, Action::Profile { agent: withdrawn })?;
    assert!(
        db.view(&project)?.agents[&worker.id()]
            .capabilities
            .is_empty()
    );
    assert_eq!(
        active.spec.allowed_model_licenses,
        Some(only(ModelLicense::Mit))
    );
    assert!(rt.settings().check_binding(b, &active.spec).is_err());
    let policy = rt
        .set_licenses(
            None,
            rt.settings().license_revision(),
            only(ModelLicense::Apache2),
        )
        .await?;
    assert_eq!(policy["effective"], json!(["Apache-2.0"]));
    assert_eq!(rt.license_policy(Some(&project))?["effective"], json!([]));
    let empty: ModelLicenses = serde_json::from_value(json!([]))?;
    rt.set_licenses(None, rt.settings().license_revision(), empty)
        .await?;
    assert!(
        rt.dashboard(Some(&project))?["recommendations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    Ok(())
}
