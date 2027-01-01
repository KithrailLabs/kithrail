//! Upgrade fixtures use private SQLCipher databases. Only the cached view
//! and schema marker simulate an older reader. The history is signed.
use super::*;

fn version(db: &Connection) -> Result<i64> {
    Ok(db.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

fn read_only(path: &Path, who: &Identity) -> Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    unlock(&db, who)?;
    check_pages(&db)?;
    Ok(db)
}

/// A v6 peer understood the failed CI record but marked the following
/// cross-round handoff as a conflict. Preserve every record and its clock.
fn failed_publication(store: &Store) -> Result<(View, Id)> {
    let mut spec = ProjectSpec::observe("Schedules", "Show stop times");
    spec.publish = true;
    let base = "a".repeat(40);
    spec.repos.push(Repository {
        name: "rail".into(),
        remote: "org/rail".into(),
        revision: base.clone(),
        branch: "main".into(),
        inputs: vec!["src".into()],
        writable: vec!["src".into()],
        excluded: vec![],
        generated: vec![],
    });
    spec.checks.push(Check {
        name: "unit".into(),
        repo: "rail".into(),
        argv: vec!["cargo".into(), "test".into()],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    });
    let project = store.create(spec)?;
    let p = &project;
    store.change_policy(p, |policy| policy.allow_publish = true)?;
    let append = |action| store.append(p, action);
    let agent = |n| -> Result<Id> {
        let agent = Agent {
            generation: None,
            weight_license: None,
            node: store.identity().id(),
            provider: "local".into(),
            model: format!("fixture-{n}"),
            family: "fixture".into(),
            profile: Profile {
                personality: None,
                name: format!("Fixture Worker {n}"),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
            capabilities: ["implement".into(), "review".into()].into(),
            context: 8192,
        };
        let id = agent.id();
        append(Action::Profile { agent })?;
        Ok(id)
    };
    let writer = agent(1)?;
    let reviewers = [agent(2)?, agent(3)?];
    let task = task_id("hours", 1, "time");
    append(Action::Objective {
        id: "hours".into(),
        title: "Show upcoming trains".into(),
        priority: Priority::Directed,
        revision: 1,
    })?;
    append(Action::Plan {
        objective: "hours".into(),
        revision: 1,
        tasks: vec![Work {
            key: "time".into(),
            title: "Display departure time".into(),
            criteria: vec!["Show the station's local time".into()],
            domain: "code".into(),
            depends: vec![],
            needs: Needs::default(),
            risk: Risk::Routine,
        }],
    })?;
    let start = |attempt: &str, agent: &str| -> Result<()> {
        append(Action::Claim {
            task: task.clone(),
            attempt: attempt.into(),
            agent: agent.into(),
            score: 100,
            until: now() + 300,
            basis: None,
        })?;
        append(Action::Start {
            attempt: attempt.into(),
        })?;
        Ok(())
    };
    start("original", &writer)?;
    append(Action::Submit {
        attempt: "original".into(),
        artifact: store.put(p, b"candidate")?,
        changes: ["rail".into()].into(),
        coauthors: BTreeSet::new(),
        usage: Usage::default(),
        rebased_from: None,
    })?;
    let candidate = store.view(p)?.attempts["original"].result.clone().unwrap();
    let finding = |key: &str| -> Result<Finding> {
        Ok(Finding {
            check: "unit".into(),
            proof: store.put(p, key.as_bytes())?,
            passed: true,
            failure: None,
        })
    };
    append(Action::Validate {
        candidate: candidate.clone(),
        checks: vec![finding("validator")?],
    })?;
    for reviewer in &reviewers {
        append(Action::Review {
            candidate: candidate.clone(),
            reviewer: reviewer.clone(),
            approve: true,
            blocking: false,
            evidence: "The station schedule displays local departures.".into(),
            suggestion: None,
            reruns: vec![finding(reviewer)?],
        })?;
    }
    append(Action::Publication {
        candidate: candidate.clone(),
        stage: Stage {
            repo: "rail".into(),
            base,
            head: "b".repeat(40),
            pr: 1,
            merge: None,
        },
    })?;
    let journal = digest(&store.view(p)?.candidates[&candidate].staged);
    append(Action::ReopenAfterCheck {
        task: task.clone(),
        round: 0,
        reason: "A required check failed for the staged change.".into(),
        failure: FailedPublication {
            candidate,
            repo: "rail".into(),
            app_id: 1,
            run_id: 17,
            enrollment: digest("fixture"),
            journal,
        },
    })?;
    start("repair", &reviewers[0])?;
    let before = store.view(p)?.attempts["repair"].clone();
    let draft = store.put(p, b"corrective source")?;
    let handoff = append(Action::Checkpoint {
        attempt: "repair".into(),
        artifact: Some(draft.clone()),
        continued_from: Some("original".into()),
        summary: "Reopen source to correct the failing schedule.".into(),
        suspend: false,
    })?;
    append(Action::Pause { paused: true })?;
    store.pause_owned(true)?;
    let mut legacy = store.view(p)?;
    assert!(legacy.attempts["repair"].contributors.contains(&writer));
    legacy.attempts.insert("repair".into(), before);
    legacy
        .conflicts
        .insert(handoff.hash(), "unrelated or inactive handoff".into());
    Ok((legacy, draft))
}

#[test]
fn v6_replays_a_quiet_peers_failed_ci_checkpoint_once_without_new_events() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("organization.sqlite");
    let who = Identity::generate();
    let initial = Store::open(&path, who.clone())?;
    let earlier = dir.path().join("before-v6-previous.kithrail-db");
    initial.db()?.pragma_update(None, "user_version", 5)?;
    initial.backup(&earlier)?;
    let earlier_bytes = fs::read(&earlier)?;
    initial.set_local(
        "upgrade-backup/v6",
        &UpgradeBackup {
            name: "before-v6-previous.kithrail-db".into(),
            bytes: earlier_bytes.len() as u64,
            created: now(),
            previous_schema: 5,
        },
    )?;
    let (legacy, draft) = failed_publication(&initial)?;
    let p = &legacy.project;
    let expected = initial.view(p)?;
    let records = initial.record_ids(p)?;
    let frontier = heads(&*initial.db()?, p)?;
    {
        let db = initial.db()?;
        store_view(&db, &legacy, &frontier, 0)?;
        db.pragma_update(None, "user_version", 6)?;
    }
    assert!(!initial.references(p)?.contains(&draft));
    drop(initial);

    let check = |store: &Store| -> Result<()> {
        let v = store.view(p)?;
        assert_eq!(digest(&v), digest(&expected));
        assert!(v.conflicts.is_empty() && v.project_paused && v.organization_paused);
        assert_eq!(v.attempts["repair"].restored_draft.as_ref(), Some(&draft));
        assert!(store.references(p)?.contains(&draft));
        assert_eq!(store.get(p, &draft)?, b"corrective source");
        assert_eq!(store.record_ids(p)?, records);
        assert_eq!(heads(&*store.db()?, p)?, frontier);
        assert_eq!(store.pending(p)?, 0);
        assert_eq!(version(&*store.db()?)?, SCHEMA);
        assert!(store.local::<UpgradeBackup>("upgrade-backup/v6")?.is_none());
        Ok(())
    };
    let upgraded = Store::open(&path, who.clone())?;
    check(&upgraded)?;
    let rollback = upgraded.upgrade_backup()?.unwrap();
    assert_eq!(rollback.previous_schema, 6);
    let saved = dir.path().join(&rollback.name);
    let original_bytes = fs::read(&saved)?;
    {
        let old = read_only(&saved, &who)?;
        assert_eq!(version(&old)?, 6);
        assert_eq!(digest(&read_view(&old, p)?), digest(&legacy));
        assert_eq!(
            old.query_row(
                "SELECT count(*) FROM local WHERE id='upgrade-backup/v6'",
                [],
                |row| row.get::<_, i64>(0)
            )?,
            1
        );
    }
    drop(upgraded);
    let again = Store::open(&path, who.clone())?;
    check(&again)?;
    assert_eq!(again.upgrade_backup()?.unwrap().name, rollback.name);

    // A staged restore replays the same way, without creating a backup of
    // the backup or pointing at an older installation's rollback files.
    let private = dir.path().join("restore");
    fs::copy(&saved, &private)?;
    let restored = Store::open_backup(&private, who)?;
    restored.prepare_restore()?;
    check(&restored)?;
    assert!(restored.upgrade_backup()?.is_none());
    assert_eq!(fs::read(&saved)?, original_bytes);
    assert_eq!(fs::read(&earlier)?, earlier_bytes);
    Ok(())
}

#[test]
fn v6_unverifiable_project_pause_rolls_back_every_project() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("organization.sqlite");
    let who = Identity::generate();
    let store = Store::open(&path, who.clone())?;
    let first = store.create(ProjectSpec::observe("First", "Signed project pause"))?;
    let second = store.create(ProjectSpec::observe("Second", "Organization pause only"))?;
    store.append(&first, Action::Pause { paused: true })?;
    store.pause_owned(true)?;
    let mut stashed = store.view(&first)?;
    assert!(stashed.project_control.is_some());
    stashed.project_control = None;
    let mut inconsistent = store.view(&second)?;
    assert!(inconsistent.organization_paused && !inconsistent.project_paused);
    // Effective pause stays true. The signed organization pause must not
    // cover up loss of a separate project pause in the projection.
    inconsistent.project_paused = true;
    {
        let db = store.db()?;
        for view in [&stashed, &inconsistent] {
            store_view(&db, view, &heads(&db, &view.project)?, 0)?;
        }
        db.pragma_update(None, "user_version", 6)?;
    }
    drop(store);
    let err = Store::open(&path, who.clone())
        .err()
        .expect("inconsistent pause");
    assert!(err.to_string().contains("saved pause"));
    let original = read_only(&path, &who)?;
    assert_eq!(version(&original)?, 6);
    assert_eq!(digest(&read_view(&original, &first)?), digest(&stashed));
    assert_eq!(
        digest(&read_view(&original, &second)?),
        digest(&inconsistent)
    );
    assert_eq!(
        original.query_row(
            "SELECT count(*) FROM local WHERE id=?1",
            [UPGRADE_KEY],
            |row| row.get::<_, i64>(0)
        )?,
        0
    );
    Ok(())
}

#[test]
fn newer_schema_is_refused_before_any_upgrade_or_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("organization.sqlite");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    db.db()?.pragma_update(None, "user_version", SCHEMA + 1)?;
    drop(db);
    for result in [
        Store::open(&path, who.clone()),
        Store::open_backup(&path, who.clone()),
    ] {
        let err = result.err().expect("refuse a newer profile");
        assert!(err.to_string().contains("newer database format"));
    }
    assert_eq!(version(&read_only(&path, &who)?)?, SCHEMA + 1);
    Ok(())
}
