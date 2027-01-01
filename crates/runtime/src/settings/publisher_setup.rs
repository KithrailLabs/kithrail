//! Local setup uses a fixture grant only. No GitHub client, provider, model
//! download or guest is started by these tests.
use super::*;
use crate::publishing::tests::enrolled;

fn fixture(root: &std::path::Path) -> Result<(Arc<Runtime>, Id, Assignment)> {
    let db = Store::open(root.join("data"), kithrail_identity::Identity::generate())?;
    let rt = Runtime::new(db.clone(), root.into(), None)?;
    let mut spec = kithrail_project::example()?.0;
    spec.publish = true;
    spec.toolchains.clear();
    spec.protected_paths.clear();
    let project = db.create(spec)?;
    db.change_policy(&project, |policy| policy.allow_publish = true)?;
    let mut assignment = enrolled(&db.view(&project)?, db.identity().id());
    assignment.replicated_input = false;
    let checkout = root.join("checkout");
    std::fs::create_dir(&checkout)?;
    assignment.roots.insert("demo".into(), checkout);
    let mut settings = rt.settings();
    settings
        .projects
        .insert(project.clone(), assignment.clone());
    rt.apply_settings(settings, None)?;
    Ok((rt, project, assignment))
}

#[tokio::test]
async fn publisher_can_keep_the_checkout_and_enable_validation_without_reenrolling() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, project, original) = fixture(root.path())?;
    let setup = |roots, replicated, validation| Control::SetupEnvironment {
        project: project.clone(),
        approved_spec: digest(&original.spec),
        expected_limits: Some(rt.settings().limits_hash()),
        while_active: None,
        validation,
        roots,
        replicated,
    };
    let before = rt.db.record_ids(&project)?;
    // The desktop sends an empty map to retain enrolled paths. An explicit
    // matching checkout on a publisher-only host needs no VM either.
    for roots in [Roots::new(), original.roots.clone()] {
        rt.control(setup(roots, false, false)).await?;
        assert_eq!(digest(&rt.settings().projects[&project]), digest(&original));
        assert!(!rt.settings().contribution.enabled);
    }
    let mut extra = original.roots.clone();
    extra.insert("other".into(), root.path().into());
    for (roots, replicated) in [
        (Roots::from([("demo".into(), root.path().into())]), false),
        (extra, false),
        (Roots::new(), true),
        (original.roots.clone(), true),
    ] {
        let error = rt
            .control(setup(roots, replicated, false))
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("withdraw local publication"),
            "{error}"
        );
        assert_eq!(digest(&rt.settings().projects[&project]), digest(&original));
    }
    // Simulate an already configured compatible host. No boot or executable
    // is needed to toggle local validation of an otherwise unchanged project.
    rt.state.lock().settings.vm = Some(Config {
        helper: root.path().join("unused"),
        image: root.path().into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Default::default(),
    });
    rt.control(setup(original.roots.clone(), false, true))
        .await?;
    let saved: Settings = rt.db.local("settings")?.unwrap();
    assert!(saved.contribution.enabled);
    assert_eq!(
        digest(&saved.projects[&project]),
        digest(&original.with_validation())
    );
    assert_eq!(rt.db.record_ids(&project)?, before);
    Ok(())
}

#[test]
fn publisher_setup_adds_a_worker_without_expanding_publication_or_reversing_withdrawal()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, project, original) = fixture(root.path())?;
    let state = rt
        .db
        .view(&project)?
        .publisher_state(rt.db.charter(&project)?.current());
    let mut settings = rt.settings();
    let worker = crate::tests::local(&project, &["classify"]);
    let mut expected = original;
    expected
        .grants
        .insert(worker.id.clone(), worker.skills.clone());
    settings.projects.insert(project.clone(), expected.clone());
    settings.bindings.insert(worker.id.clone(), worker);
    let approved = rt.state.lock().configuration.child_token();
    rt.commit_settings(
        settings,
        Some(&approved),
        None,
        Some((&project, state.clone())),
    )?;
    let saved: Settings = rt.db.local("settings")?.unwrap();
    assert_eq!(digest(&saved.projects[&project]), digest(&expected));
    assert!(saved.bindings["local"].projects.contains(&project));
    let later = rt.state.lock().configuration.child_token();
    rt.withdraw_publisher(&project)?;
    assert!(
        rt.commit_settings(saved, Some(&later), None, Some((&project, state)))
            .is_err()
    );
    let current: Settings = rt.db.local("settings")?.unwrap();
    assert!(current.projects[&project].publication.is_none());
    assert!(current.projects[&project].publication_epoch.is_none());
    Ok(())
}

#[test]
fn publisher_setup_rechecks_authority_inside_the_final_write() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (rt, project, original) = fixture(root.path())?;
    let state = rt
        .db
        .view(&project)?
        .publisher_state(rt.db.charter(&project)?.current());
    let saved = || -> Result<_> {
        Ok((
            rt.db.local::<Value>("settings")?,
            rt.db.local::<Value>(incarnation::KEY)?,
        ))
    };
    let before = saved()?;
    let revision = rt.state.lock().configuration.child_token();
    let save = |settings| {
        rt.commit_settings(
            settings,
            Some(&revision),
            None,
            Some((&project, state.clone())),
        )
    };
    let mut extended = rt.settings();
    extended
        .projects
        .get_mut(&project)
        .unwrap()
        .publication
        .as_mut()
        .unwrap()
        .expires += 60;
    assert!(save(extended).is_err());
    assert_eq!(saved()?, before);
    // A local grant can expire with no revision bump. The assignment is
    // unchanged, so ordinary differential validation alone would skip it.
    let set_grant = |grant| {
        rt.state
            .lock()
            .settings
            .projects
            .get_mut(&project)
            .unwrap()
            .publication = grant
    };
    let mut expired = original.publication.clone().unwrap();
    expired.expires = now() - 1;
    set_grant(Some(expired));
    assert!(
        save(rt.settings())
            .unwrap_err()
            .to_string()
            .contains("publisher grant")
    );
    set_grant(original.publication);
    assert_eq!(saved()?, before);
    // A signed policy update does not change the local configuration token.
    rt.db
        .change_policy(&project, |policy| policy.allow_publish = false)?;
    rt.db
        .change_policy(&project, |policy| policy.allow_publish = true)?;
    assert!(!revision.is_cancelled());
    let mut changed = rt.settings();
    changed.max_generations += 1;
    assert!(
        save(changed)
            .unwrap_err()
            .to_string()
            .contains("Publication changed")
    );
    assert_eq!(saved()?, before);
    Ok(())
}
