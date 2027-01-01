use anyhow::Result;
use kithrail_core::*;
use kithrail_identity::Identity;
use kithrail_store::*;
use tempfile::tempdir;

#[test]
fn local_write_failure_rolls_back_the_shared_objective_and_search_index() -> Result<()> {
    // Serialization occurs after the event and its search entry are inserted.
    #[derive(Default, serde::Deserialize, Eq, PartialEq)]
    struct FailedWrite;
    impl serde::Serialize for FailedWrite {
        fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("simulated local write failure"))
        }
    }
    let dir = tempdir()?;
    let db = Store::open(dir.path().join("profile"), Identity::generate())?;
    let p = db.create(ProjectSpec::observe("Example", "Document updates"))?;
    let before = db.record_ids(&p)?;
    let result = db.append_objective_with_local(
        &p,
        Action::Objective {
            id: id(),
            title: "UncommittedObjective".into(),
            priority: Priority::Directed,
            revision: 1,
        },
        ("restriction", &FailedWrite, &FailedWrite),
        None,
        |_, _, _: Option<String>| Ok(()),
    );
    assert!(
        result
            .err()
            .unwrap()
            .to_string()
            .contains("simulated local write failure")
    );
    assert_eq!(db.record_ids(&p)?, before);
    assert!(db.view(&p)?.objectives.is_empty());
    assert!(db.search(&p, "UncommittedObjective", 1024)?.is_empty());
    assert!(db.local::<FailedWrite>("restriction")?.is_none());
    Ok(())
}

fn memory(title: &str) -> Action {
    Action::Knowledge {
        note: Note {
            title: title.into(),
            text: "Use a fixed simulation step for timetables".into(),
            evidence: vec![],
            alternatives: vec![],
            links: vec![],
        },
    }
}
#[test]
fn encrypted_recovery_and_account_reservations() -> Result<()> {
    let dir = tempdir()?;
    let alice = Identity::generate();
    let path = dir.path().join("data");
    let db = Store::open(&path, alice.clone())?;
    let p = db.create(ProjectSpec::observe("Rail", "Simulation"))?;
    db.append(&p, memory("Engineering decision"))?;
    db.append(&p, memory("Same content"))?;
    let hash = db.put(&p, b"test artifact")?;
    assert_eq!(db.put(&p, b"test artifact")?, hash);
    assert_eq!(db.search(&p, "step OR \" timetables", 1024)?.len(), 1);
    assert!(db.search(&p, "timetables", 5)?.is_empty());
    let a = Allowance {
        capacity: 100,
        cap_micros: 1000,
        ..Default::default()
    };
    db.configure_allowance("local", a)?;
    let exposure = Exposure {
        units: 80,
        micros: 900,
    };
    db.reserve("local", "job1".into(), exposure.clone(), false)?;
    assert!(
        db.reserve(
            "local",
            "job2".into(),
            Exposure {
                units: 1,
                micros: 1
            },
            false
        )
        .is_err()
    );
    assert!(
        db.reserve(
            "local",
            "job2".into(),
            Exposure {
                units: 1,
                micros: 101
            },
            true
        )
        .is_err()
    );
    let backup = dir.path().join("backup.db");
    db.set_local("settings", &true)?;
    db.set_local("account-authorization/primary", &true)?;
    db.backup(&backup)?;
    assert!(db.backup(&backup).is_err());
    #[cfg(windows)]
    kithrail_windows::check_private(&backup, false)?;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    assert_eq!(
        std::fs::metadata(&backup)?.permissions().mode() & 0o777,
        0o600
    );
    assert!(
        !std::fs::read(&backup)?
            .windows(9)
            .any(|s| s == b"timetable" || s == b"SQLite fo")
    );
    assert!(Store::open(&backup, Identity::generate()).is_err());
    let db = Store::open(&backup, alice)?;
    db.prepare_restore()?;
    assert_eq!(db.local::<bool>("settings")?, None);
    assert_eq!(db.local::<bool>("restored-settings")?, Some(true));
    assert_eq!(db.local::<bool>("account-authorization/primary")?, None);
    assert_eq!(db.get(&p, &hash)?, b"test artifact");
    assert_eq!(db.allowance("local")?.outstanding["job1"], exposure);
    db.settle(
        "local",
        "job1",
        &Exposure {
            units: 60,
            micros: 820,
        },
    )?;
    assert!(db.settle("local", "job1", &exposure).is_err());
    assert_eq!(db.allowance("local")?.available(now(), false).units, 20);
    assert_eq!(db.search(&p, "timetables", 1024)?.len(), 1);
    Ok(())
}

#[test]
fn partitions_reordering_revocation_and_forgery() -> Result<()> {
    let dir = tempdir()?;
    let open = |n: &str| Store::open(dir.path().join(n), Identity::generate());
    let a = open("a")?;
    let b = open("b")?;
    let c = open("c")?;
    let p = a.create(ProjectSpec::observe("Sierra", "first"))?;
    let issuer = a.identity().id();
    for node in [&b, &c] {
        let invite = a.invite(
            &p,
            Grant {
                device: node.identity().device(),
                role: Role::Contributor,
                trusted: false,
                expires: 0,
            },
            600,
        )?;
        node.join(&issuer, &invite)?;
    }
    let current = a.charter(&p)?;
    b.update(&p, &current)?;
    let seed = a.records(&p, &a.record_ids(&p)?)?;
    for node in [&b, &c] {
        node.ingest(&p, &seed)?;
    }
    let b1 = b.append(&p, memory("B1"))?;
    let b2 = b.append(&p, memory("B2"))?;
    let c1 = c.append(&p, memory("C1"))?;
    assert!(c.append(&p, Action::Pause { paused: true }).is_err());
    let mut forged = c1.clone();
    forged.value.action = Action::Pause { paused: true };
    assert!(b.ingest(&p, &[forged]).is_err());
    b.ingest(&p, std::slice::from_ref(&c1))?;
    a.ingest(&p, &[b2.clone(), c1.clone()])?;
    assert_eq!(a.pending(&p)?, 1);
    for node in [&a, &b, &c] {
        node.ingest(&p, &[b1.clone(), c1.clone(), b2.clone()])?;
        assert_eq!(node.ingest(&p, &[b1.clone(), b2.clone()])?, 0);
        assert_eq!(node.pending(&p)?, 0);
        assert_eq!(node.view(&p)?.knowledge.len(), 3);
        assert_eq!(digest(&node.view(&p)?), digest(&a.view(&p)?));
    }
    let old = c.append(&p, memory("offline"))?;
    let h = a.put(&p, b"private")?;
    let mut bytes = a.packet(&p, &h)?;
    b.accept_packet(&p, &h, &bytes)?;
    bytes[10] ^= 1;
    assert!(b.accept_packet(&p, &h, &bytes).is_err());
    a.revoke(&p, &c.identity().id())?;
    b.update(&p, &a.charter(&p)?)?;
    c.update(&p, &a.charter(&p)?)?;
    assert!(c.append(&p, memory("revoked")).is_err());
    assert!(c.update(&p, &current).is_err());
    a.ingest(&p, &[old])?;
    assert_eq!(a.view(&p)?.knowledge.len(), 3);
    assert_eq!(a.view(&p)?.conflicts.len(), 1);
    assert_eq!(b.get(&p, &h)?, b"private");
    Ok(())
}
#[test]
fn reserve_releases_only_when_window_known() {
    let mut a = Allowance {
        capacity: 1000,
        start: 100,
        reset: Some(500),
        estimated: false,
        ..Default::default()
    };
    assert_eq!(a.reserve_floor(400, false), 200);
    assert_eq!(a.reserve_floor(450, false), 125);
    assert_eq!(a.reserve_floor(500, false), 50);
    assert_eq!(a.reserve_floor(200, true), 50);
    a.estimated = true;
    assert_eq!(a.reserve_floor(499, false), 200);
}

#[test]
fn advertised_budget_and_reservations_observe_the_same_window() -> Result<()> {
    let mut window = Allowance {
        capacity: 100,
        spent: 40,
        start: 100,
        reset: Some(200),
        estimated: false,
        cap_micros: 1_200,
        billed_micros: 100,
        ..Default::default()
    };
    let bound = Exposure {
        units: 2,
        micros: 500,
    };
    for urgent in [false, true] {
        assert_eq!(window.available(99, urgent), Exposure::default());
        assert!(
            window
                .hold("early".into(), bound.clone(), 99, urgent)
                .is_err()
        );
    }
    assert_eq!(window.available(100, false).units, 40);
    assert_eq!(window.available(100, true).units, 55);
    window.hold("pending".into(), bound.clone(), 100, false)?;
    let last = window.available(199, false);
    assert_eq!((last.units, last.micros), (53, 600));
    for at in [200, 201, u64::MAX] {
        for urgent in [false, true] {
            assert_eq!(window.available(at, urgent), Exposure::default());
        }
    }
    // A closed window hides capacity but keeps the statement reconcilable.
    assert_eq!(window.outstanding["pending"], bound);
    window.settle(
        "pending",
        &Exposure {
            units: 1,
            micros: 300,
        },
    )?;
    assert_eq!((window.spent, window.billed_micros), (41, 400));
    assert!(window.outstanding.is_empty());
    assert!(window.hold("late".into(), bound, 200, true).is_err());
    assert_eq!(window.available(200, false), Exposure::default());

    let mut unknown = Allowance {
        reset: None,
        estimated: true,
        ..window.clone()
    };
    assert_eq!(unknown.available(99, false), Exposure::default());
    assert_eq!(unknown.available(200, false).units, 39);
    assert_eq!(unknown.available(u64::MAX, false).micros, 800);
    unknown.reset = Some(220);
    assert_eq!(unknown.available(220, true), Exposure::default());
    Ok(())
}

#[test]
fn linear_history_matches_causal_replay_and_excludes_private_discussions() -> Result<()> {
    let dir = tempdir()?;
    let a = Store::open(dir.path().join("owner"), Identity::generate())?;
    let b = Store::open(dir.path().join("worker"), Identity::generate())?;
    let project = a.create(ProjectSpec::observe("Records", "History"))?;
    let invite = a.invite(
        &project,
        Grant {
            device: b.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    b.join(&a.identity().id(), &invite)?;
    b.ingest(&project, &a.records(&project, &a.record_ids(&project)?)?)?;
    for round in 0..10 {
        let (src, dst) = if round % 2 == 0 { (&a, &b) } else { (&b, &a) };
        let mut batch = vec![];
        for n in 0..12 {
            batch.push(src.append(
                &project,
                Action::Message {
                    channel: Channel::Project,
                    agent: None,
                    text: format!("artifacts round {round} record {n}"),
                },
            )?);
        }
        batch.push(src.append(&project, memory(&format!("Decision {round}")))?);
        assert_eq!(dst.ingest(&project, &batch)?, 13);
        assert_eq!(dst.ingest(&project, &batch)?, 0);
        assert_eq!(digest(&src.view(&project)?), digest(&dst.view(&project)?));
    }
    let valid = digest(&a.view(&project)?);
    a.rebuild(&project)?;
    b.rebuild(&project)?;
    assert_eq!(valid, digest(&a.view(&project)?));
    assert_eq!(valid, digest(&b.view(&project)?));
    let sent = a
        .identity()
        .direct(&project, &b.identity().device(), "undisclosed-token")?;
    a.append(
        &project,
        Action::Message {
            channel: Channel::Direct(b.identity().id()),
            agent: None,
            text: sent,
        },
    )?;
    assert!(!a.search(&project, "artifacts", 10000)?.is_empty());
    assert!(
        a.decisions(&a.view(&project)?, "artifacts", 10000)?
            .is_empty()
    );
    assert!(a.search(&project, "undisclosed hpke1", 10000)?.is_empty());
    a.rebuild(&project)?;
    assert!(a.search(&project, "undisclosed hpke1", 10000)?.is_empty());
    assert_eq!(a.recent(&project, 5)?.len(), 5);
    Ok(())
}

#[test]
fn encrypted_quota_is_atomic_and_collection_respects_pending_references() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("node");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let p = db.create(ProjectSpec::observe("Studio", "A quiet office"))?;
    let other = db.create(ProjectSpec::observe("Second", "Another project"))?;
    db.set_cache_limit(52);
    let lease = db.preserve();
    let id = db.put(&p, b"rail")?;
    assert_eq!(db.put(&p, b"rail")?, id);
    assert_eq!(db.cache_usage()?, 52);
    assert_eq!(db.cache_remaining()?, 0);
    assert!(db.put(&other, b"rail").is_err());
    assert_eq!(db.collect_unreferenced(&p, &Default::default())?, 0);
    db.append(
        &p,
        Action::Knowledge {
            note: Note {
                title: "Map".into(),
                text: "A recorded route".into(),
                evidence: vec![id.clone()],
                alternatives: vec![],
                links: vec![],
            },
        },
    )?;
    drop(lease);
    assert_eq!(db.collect_unreferenced(&p, &Default::default())?, 0);
    db.set_cache_limit(104);
    // A complete writer can fit between reading the private roots and
    // sweeping. Its lease has ended by the time the collector takes the lock.
    let collected = db.collect_with_private_refs(&p, || {
        let _lease = db.preserve();
        db.put(&p, b"temp")?;
        Ok(Default::default())
    })?;
    assert_eq!(collected, 0);
    assert_eq!(db.cache_usage()?, 104);
    assert_eq!(db.collect_unreferenced(&p, &Default::default())?, 1);
    assert_eq!(db.cache_usage()?, 52);
    drop(db);
    let db = Store::open(&path, who)?;
    assert_eq!(db.cache_usage()?, 52);
    assert_eq!(db.get(&p, &id)?, b"rail");
    Ok(())
}

#[test]
fn every_plan_obeys_the_risk_floor_and_guidance_starts_a_new_round() -> Result<()> {
    let dir = tempdir()?;
    let db = Store::open(dir.path().join("node"), Identity::generate())?;
    let p = db.create(ProjectSpec::observe("Dispatch", "A small railway"))?;
    let post = |action| db.append(&p, action);
    post(Action::Objective {
        id: "billing".into(),
        title: "Change billing permissions".into(),
        revision: 1,
        priority: Priority::Directed,
    })?;
    let step = Work {
        key: "task".into(),
        domain: "code".into(),
        title: "Make an edit".into(),
        risk: Risk::Routine,
        criteria: vec!["Review new defaults".into()],
        depends: vec![],
        needs: Needs::default(),
    };
    post(Action::Plan {
        objective: "billing".into(),
        revision: 1,
        tasks: vec![step],
    })?;
    let task = task_id("billing", 1, "task");
    assert_eq!(db.view(&p)?.tasks[&task].work.risk, Risk::Reserved);
    let answer = || Action::Answer {
        task: task.clone(),
        round: 0,
        question: "Which policy should we use?".into(),
        text: "Follow the owner policy".into(),
    };
    assert!(post(answer()).is_err());
    post(Action::Question {
        task: task.clone(),
        round: 0,
        text: "Which policy should we use?".into(),
    })?;
    let view = db.view(&p)?;
    assert_eq!(view.state(&view.tasks[&task], now()), State::Blocked);
    assert!(
        post(Action::Answer {
            task: task.clone(),
            round: 0,
            question: "A different question".into(),
            text: "Yes".into()
        })
        .is_err()
    );
    post(answer())?;
    assert!(
        post(Action::Question {
            task: task.clone(),
            round: 0,
            text: "Stale attempt".into()
        })
        .is_err()
    );
    assert!(
        post(Action::Cancel {
            task: task.clone(),
            round: 0
        })
        .is_err()
    );
    assert!(
        post(Action::Reopen {
            task: task.clone(),
            round: 0,
            accepted: None,
            reason: "Outdated view".into()
        })
        .is_err()
    );
    let view = db.view(&p)?;
    assert_eq!(view.tasks[&task].round, 1);
    assert_eq!(view.state(&view.tasks[&task], now()), State::Reopened);
    assert_eq!(
        minimum_risk("Design compatible colors for a chargeable battery"),
        Risk::Routine
    );
    assert_eq!(minimum_risk("Apply save-file migrations"), Risk::High);
    Ok(())
}

#[test]
fn completed_review_format_keeps_the_charge_and_cannot_unlock_a_later_call() -> Result<()> {
    let root = tempdir()?;
    let who = Identity::generate();
    let path = root.path().join("ledger");
    let db = Store::open(&path, who.clone())?;
    db.configure_allowance(
        "shared",
        Allowance {
            capacity: 10,
            ..Default::default()
        },
    )?;
    let work = digest(&("included-review/v1", "project", "candidate", "agent"));
    let unit = Exposure {
        units: 1,
        micros: 0,
    };
    let original = id();
    let first = db.reserve_for(
        "shared",
        original.clone(),
        unit.clone(),
        true,
        Some(work.clone()),
    )?;
    assert!(
        db.acknowledge_review_format("shared", &digest(&"different"), &original)
            .is_err()
    );
    assert_eq!(db.allowance("shared")?, first);
    db.acknowledge_review_format("shared", &work, &original)?;
    drop(db);
    let db = Store::open(&path, who)?;
    let after = db.allowance("shared")?;
    assert!(after.pending_work.is_empty());
    assert_eq!(after.outstanding, first.outstanding);
    assert_eq!(after.available(now(), true), first.available(now(), true));
    let correction = id();
    let both = db.reserve_for(
        "shared",
        correction.clone(),
        unit.clone(),
        true,
        Some(work.clone()),
    )?;
    assert_eq!(both.outstanding.len(), 2);
    assert!(
        db.acknowledge_review_format("shared", &work, &original)
            .is_err()
    );
    assert_eq!(db.allowance("shared")?, both);
    db.settle("shared", &original, &unit)?;
    db.acknowledge_review_format("shared", &work, &original)?;
    let current = db.allowance("shared")?;
    assert_eq!(current.pending_work[&work], correction);
    assert_eq!(current.spent, 1);
    assert_eq!(current.outstanding.len(), 1);
    let finished = db.settle("shared", &correction, &unit)?;
    assert_eq!(finished.spent, 2);
    assert_eq!(finished.billed_micros, 0);
    assert!(finished.outstanding.is_empty() && finished.pending_work.is_empty());
    Ok(())
}

#[test]
fn multi_section_review_admission_respects_concurrent_calls_and_reserves_only_one() -> Result<()> {
    let root = tempdir()?;
    let db = Store::open(root.path().join("ledger"), Identity::generate())?;
    let account = "shared";
    db.configure_allowance(
        account,
        Allowance {
            capacity: 3,
            reserve_percent: 34,
            emergency_percent: 0,
            ..Default::default()
        },
    )?;
    let unit = Exposure {
        units: 1,
        micros: 0,
    };
    let requests = (0..8)
        .map(|i| {
            let db = db.clone();
            let unit = unit.clone();
            std::thread::spawn(move || {
                let key = digest(&("project", i, "review"));
                db.reserve_for_with_minimum(account, id(), unit, false, Some(key), 2)
            })
        })
        .collect::<Vec<_>>();
    let successful = requests
        .into_iter()
        .map(|t| t.join().unwrap())
        .filter(Result::is_ok)
        .count();
    assert_eq!(successful, 1);
    let state = db.allowance(account)?;
    assert_eq!(state.available(now(), false).units, 1);
    assert_eq!(state.available(now(), true).units, 2);
    assert_eq!(state.pending_work.len(), 1);
    assert_eq!(state.outstanding.len(), 1);
    assert_eq!(state.outstanding.values().next(), Some(&unit));
    for (work, minimum) in [(None, 2), (Some(digest(&"a")), 0), (Some(digest(&"b")), 3)] {
        assert!(
            db.reserve_for_with_minimum(account, id(), unit.clone(), true, work, minimum)
                .is_err()
        );
    }
    assert_eq!(db.allowance(account)?, state);
    assert_eq!(db.billing_history(account, None)?.len(), 2);
    let last = db.reserve_for_with_minimum(account, id(), unit, true, Some(digest(&"c")), 2)?;
    assert_eq!(last.outstanding.len(), 2);
    assert_eq!(last.available(now(), true).units, 1);
    assert_eq!(last.spent, 0);
    Ok(())
}

#[test]
fn one_unresolved_included_call_per_account_and_work_item() -> Result<()> {
    let root = tempdir()?;
    let path = root.path().join("ledger");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let policy = Allowance {
        capacity: 100,
        ..Default::default()
    };
    let unit = Exposure {
        units: 1,
        micros: 0,
    };
    let scope = digest(&("project", "plan", 1));
    for account in ["shared", "alternative"] {
        db.configure_allowance(account, policy.clone())?;
    }
    let attempts: Vec<_> = (0..8)
        .map(|_| {
            let (db, unit, scope) = (db.clone(), unit.clone(), scope.clone());
            std::thread::spawn(move || db.reserve_for("shared", id(), unit, true, Some(scope)))
        })
        .collect();
    let successes = attempts
        .into_iter()
        .map(|t| t.join().unwrap())
        .filter(Result::is_ok)
        .count();
    assert_eq!(successes, 1);
    let ledger = db.allowance("shared")?;
    let original = &ledger.pending_work[&scope];
    assert_eq!(ledger.outstanding.len(), 1);
    assert_eq!(ledger.outstanding[original], unit);
    assert_eq!(db.billing_history("shared", None)?.len(), 2);
    // Changing limits and opening a fresh connection must preserve the hold.
    db.configure_allowance("shared", policy)?;
    drop(db);
    let db = Store::open(&path, who)?;
    assert_eq!(db.allowance("shared")?, ledger);
    let reserve =
        |account, work: &Id| db.reserve_for(account, id(), unit.clone(), true, Some(work.clone()));
    assert!(reserve("shared", &scope).is_err());
    reserve("alternative", &scope)?;
    let revision = digest(&("project", "plan", 2));
    reserve("shared", &revision)?;
    assert!(
        db.settle(
            "shared",
            original,
            &Exposure {
                units: 2,
                micros: 0
            }
        )
        .is_err()
    );
    assert!(reserve("shared", &scope).is_err());
    db.settle("shared", original, &unit)?;
    let next = reserve("shared", &scope)?;
    assert_ne!(next.pending_work[&scope], *original);
    assert!(db.settle("shared", original, &unit).is_err());
    assert!(reserve("shared", &revision).is_err());
    assert_eq!(next.spent, 1);
    assert_eq!(next.pending_work.len(), 2);
    assert_eq!(next.billed_micros, 0);
    assert_eq!(db.allowance("shared")?, next);
    Ok(())
}

#[test]
fn metered_reservations_are_exclusive_even_with_a_larger_account_limit() -> Result<()> {
    let root = tempdir()?;
    let db = Store::open(root.path().join("ledger"), Identity::generate())?;
    let a = Allowance {
        capacity: 100,
        cap_micros: 100_000,
        ..Default::default()
    };
    db.configure_allowance("shared", a.clone())?;
    let mut threads = vec![];
    for i in 0..10 {
        let other = db.clone();
        threads.push(std::thread::spawn(move || {
            other
                .reserve(
                    "shared",
                    format!("slot{i}"),
                    Exposure {
                        units: 1,
                        micros: 100,
                    },
                    true,
                )
                .is_ok()
        }));
    }
    assert_eq!(
        threads
            .into_iter()
            .filter_map(|t| t.join().ok())
            .filter(|success| *success)
            .count(),
        1
    );
    db.configure_allowance("shared", a)?;
    assert_eq!(db.allowance("shared")?.outstanding.len(), 1);
    assert!(
        db.reserve(
            "shared",
            "extra".into(),
            Exposure {
                units: 1,
                micros: 0
            },
            true
        )
        .is_err()
    );
    let mut future = Allowance {
        start: 1000,
        capacity: 100,
        ..Default::default()
    };
    assert!(
        future
            .hold(
                "early".into(),
                Exposure {
                    units: 1,
                    micros: 0
                },
                500,
                true
            )
            .is_err()
    );
    assert!(
        future
            .hold(
                "too-many".into(),
                Exposure {
                    units: 96,
                    micros: 0
                },
                1000,
                true
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn visual_checks_require_review_of_the_current_pixels() -> Result<()> {
    let temp = tempdir()?;
    let db = Store::open(temp.path().join("db"), Identity::generate())?;
    for (n, visual_models, approve) in [(0, false, false), (1, false, true), (2, true, true)] {
        let mut spec = ProjectSpec::observe("Render test", "Inspect the platform");
        spec.allowed_providers.insert("claude".into());
        spec.repos.push(Repository {
            name: "game".into(),
            branch: "main".into(),
            remote: "org/game".into(),
            revision: "a".repeat(40),
            inputs: vec!["src".into()],
            writable: vec!["src".into()],
            excluded: vec![],
            generated: vec![],
        });
        spec.checks.push(Check {
            name: "visual".into(),
            repo: "game".into(),
            argv: vec![
                "/opt/tools/bin/kithrail-visual".into(),
                "src/game.tscn".into(),
            ],
            visual: true,
            capture_after_stdout: None,
            expected_stdout: None,
        });
        spec.toolchains
            .insert("display".into(), "xvfb-software".into());
        let p = db.create(spec)?;
        let mut agents = vec![];
        let add = |a| db.append(&p, a);
        for i in 0..3 {
            let mut capabilities =
                std::collections::BTreeSet::from(["implement".to_owned(), "review".to_owned()]);
            if visual_models && i > 0 {
                capabilities.insert("visual".to_owned());
            }
            let a = Agent {
                generation: None,
                weight_license: None,
                node: db.identity().id(),
                provider: if i == 0 {
                    "local".into()
                } else {
                    "claude".into()
                },
                model: format!("model{i}"),
                family: format!("family{i}"),
                profile: Profile {
                    personality: None,
                    name: format!("Review{i}"),
                    presentation: "neutral".into(),
                    avatar: Avatar::default(),
                },
                capabilities,
                context: 8192,
            };
            agents.push(a.id());
            add(Action::Profile { agent: a })?;
        }
        add(Action::Objective {
            id: "o".into(),
            title: "Platform sign".into(),
            priority: Priority::Directed,
            revision: 1,
        })?;
        add(Action::Plan {
            objective: "o".into(),
            revision: 1,
            tasks: vec![Work {
                key: "one".into(),
                domain: "art".into(),
                title: "Add signage".into(),
                criteria: vec!["Platform sign is legible".into()],
                depends: vec![],
                needs: Needs::default(),
                risk: Risk::Routine,
            }],
        })?;
        let task = task_id("o", 1, "one");
        add(Action::Claim {
            basis: None,
            task,
            agent: agents[0].clone(),
            attempt: "a".into(),
            score: 100,
            until: now() + 120,
        })?;
        add(Action::Start {
            attempt: "a".into(),
        })?;
        add(Action::Submit {
            rebased_from: None,
            attempt: "a".into(),
            artifact: digest(&n),
            changes: ["game".to_owned()].into(),
            coauthors: Default::default(),
            usage: Usage::default(),
        })?;
        let id = db.view(&p)?.attempts["a"].result.clone().unwrap();
        let finding = |index: usize| Finding {
            failure: None,
            proof: digest(&(n, index)),
            passed: true,
            check: "visual".into(),
        };
        add(Action::Validate {
            candidate: id.clone(),
            checks: vec![finding(0)],
        })?;
        for (index, reviewer) in agents.iter().enumerate().skip(1) {
            add(Action::Review {
                candidate: id.clone(),
                reviewer: reviewer.clone(),
                blocking: false,
                approve: true,
                evidence: "The sign text follows the station selection in the scene.".into(),
                suggestion: None,
                reruns: vec![finding(index)],
            })?;
        }
        let gate = || -> Result<Gate> {
            let v = db.view(&p)?;
            Ok(v.candidates[&id].gate(v.epoch, &v.spec))
        };
        if visual_models {
            assert_eq!(gate()?, Gate::Approved);
            continue;
        }
        assert_eq!(gate()?, Gate::Visual);
        let decide = |proofs| Action::VisualAssessment {
            candidate: id.clone(),
            proofs,
            approve,
            evidence: "The signs show the active platform at the expected size.".into(),
        };
        let mut proofs = (0..3)
            .map(|i| finding(i).proof)
            .collect::<std::collections::BTreeSet<_>>();
        assert!(add(decide([finding(0).proof].into())).is_err());
        proofs.insert(digest(&"stale"));
        assert!(add(decide(proofs.clone())).is_err());
        proofs.remove(&digest(&"stale"));
        add(decide(proofs.clone()))?;
        assert_eq!(
            gate()?,
            if approve {
                Gate::Approved
            } else {
                Gate::Rejected
            }
        );
        assert!(add(decide(proofs)).is_err());
        db.rebuild(&p)?;
        assert_eq!(
            gate()?,
            if approve {
                Gate::Approved
            } else {
                Gate::Rejected
            }
        );
    }
    Ok(())
}

#[test]
fn account_grant_commits_with_allowance_and_node_settings() -> Result<()> {
    let tmp = tempdir()?;
    let db = Store::open(tmp.path().join("account"), Identity::generate())?;
    let old = Allowance {
        capacity: 15,
        ..Default::default()
    };
    db.configure_account("shared", old, &"original", &"settings one")?;
    db.reserve(
        "shared",
        "pending".into(),
        Exposure {
            units: 1,
            micros: 0,
        },
        false,
    )?;
    let new = Allowance {
        capacity: 200,
        ..Default::default()
    };
    // Deliberately fail serialization *after* inserting the authorization.
    let corrupt = std::collections::BTreeMap::from([(vec![0, 1], false)]);
    assert!(
        db.configure_account("shared", new.clone(), &"incorrect", &corrupt)
            .is_err()
    );
    assert_eq!(db.allowance("shared")?.capacity, 15);
    assert_eq!(
        db.local::<String>("account-authorization/shared")?
            .as_deref(),
        Some("original")
    );
    assert_eq!(
        db.local::<String>("settings")?.as_deref(),
        Some("settings one")
    );
    db.configure_account("shared", new, &"replacement", &"settings two")?;
    assert_eq!(db.allowance("shared")?.capacity, 200);
    assert_eq!(db.allowance("shared")?.outstanding.len(), 1);
    assert_eq!(
        db.local::<String>("account-authorization/shared")?
            .as_deref(),
        Some("replacement")
    );
    assert_eq!(
        db.local::<String>("settings")?.as_deref(),
        Some("settings two")
    );
    Ok(())
}

#[test]
fn local_usage_and_account_receipts_are_durable_and_private() -> Result<()> {
    let dir = tempdir()?;
    let alice = Identity::generate();
    let path = dir.path().join("measured.sqlite");
    let db = Store::open(&path, alice.clone())?;
    let p = db.create(ProjectSpec::observe("Rail", "Stations"))?;
    let before = db.view(&p)?;
    let sample = ModelUsage {
        agent: id(),
        model: "local-1".into(),
        provider: "local".into(),
        activity: "Reviewing".into(),
        input: 40,
        output: 29,
        millis: 124,
        peak_mib: 640,
        ..Default::default()
    };
    db.record_generation(&p, sample.clone())?;
    db.record_generation(
        &p,
        ModelUsage {
            interruptions: 1,
            input: 0,
            output: 0,
            peak_mib: 190,
            unreported: 1,
            ..sample.clone()
        },
    )?;
    db.record_generation(
        &p,
        ModelUsage {
            activity: "Planning".into(),
            failures: 1,
            ..sample
        },
    )?;
    db.configure_allowance(
        "fixture",
        Allowance {
            capacity: 100,
            cap_micros: 1000,
            ..Default::default()
        },
    )?;
    let exposure = Exposure {
        units: 1,
        micros: 1000,
    };
    db.reserve("fixture", "first".into(), exposure.clone(), false)?;
    assert!(
        db.reserve("fixture", "second".into(), exposure, false)
            .is_err()
    );
    assert!(
        db.settle(
            "fixture",
            "first",
            &Exposure {
                units: 1,
                micros: 1001
            }
        )
        .is_err()
    );
    assert_eq!(db.billing_history("fixture", None)?.len(), 2);
    db.settle(
        "fixture",
        "first",
        &Exposure {
            units: 1,
            micros: 400,
        },
    )?;
    drop(db);
    let db = Store::open(&path, alice)?;
    assert_eq!(db.allowances()?["fixture"].billed_micros, 400);
    let usage = db.generation_stats(&p)?;
    assert_eq!(usage.len(), 2);
    let row = usage.iter().find(|v| v.activity == "Reviewing").unwrap();
    assert_eq!(
        (
            row.calls,
            row.millis,
            row.input,
            row.output,
            row.unreported,
            row.peak_mib,
            row.interruptions
        ),
        (2, 248, 40, 29, 1, 640, 1)
    );
    let history = db.billing_history("fixture", None)?;
    assert_eq!(history.len(), 3);
    assert_eq!(history[0]["details"]["actual"]["micros"], 400);
    assert_eq!(
        db.billing_history("fixture", history[0]["id"].as_u64())?,
        history[1..]
    );
    assert_eq!(
        serde_json::to_value(db.view(&p)?)?,
        serde_json::to_value(before)?
    );
    assert!(db.search(&p, "fixture", 1024)?.is_empty());
    Ok(())
}

#[test]
fn reopening_an_accepted_decision_invalidates_its_transitive_consumers_after_replay() -> Result<()>
{
    let tmp = tempdir()?;
    let db = Store::open(tmp.path().join("db"), Identity::generate())?;
    let p = db.create(ProjectSpec::observe(
        "Notices",
        "Document local train service",
    ))?;
    let add = |action| db.append(&p, action);
    let mut agents = vec![];
    for i in 0..3 {
        let agent = Agent {
            generation: None,
            weight_license: None,
            node: db.identity().id(),
            provider: "local".into(),
            model: format!("writer{i}"),
            family: "family".into(),
            profile: Profile {
                personality: None,
                name: format!("Writer{i}"),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
            capabilities: ["implement".to_owned(), "review".to_owned()].into(),
            context: 8192,
        };
        agents.push(agent.id());
        add(Action::Profile { agent })?;
    }
    let work = |k: &str, deps: &[&str]| Work {
        key: k.into(),
        domain: "rail".into(),
        title: format!("Write notice {k}"),
        criteria: vec!["State the departure time".into()],
        depends: deps.iter().map(|s| s.to_string()).collect(),
        needs: Needs::default(),
        risk: Risk::Routine,
    };
    add(Action::Objective {
        id: "rail".into(),
        title: "Prepare the route handbook".into(),
        priority: Priority::Directed,
        revision: 1,
    })?;
    add(Action::Plan {
        objective: "rail".into(),
        revision: 1,
        tasks: vec![
            work("east", &[]),
            work("west", &[]),
            work("board", &["east", "west"]),
            work("guide", &["board"]),
        ],
    })?;
    let task = |k: &str| task_id("rail", 1, k);
    let claim = |k: &str, name: &str| Action::Claim {
        basis: None,
        task: task(k),
        agent: agents[0].clone(),
        attempt: name.into(),
        score: 50,
        until: now() + 120,
    };
    let accept = |id: &str| Action::Accept {
        candidate: id.into(),
        receipts: vec![],
    };
    let mut accepted = Map::new();
    for k in ["east", "west", "board", "guide"] {
        add(claim(k, k))?;
        add(Action::Start { attempt: k.into() })?;
        add(Action::Submit {
            rebased_from: None,
            attempt: k.into(),
            artifact: digest(&k),
            changes: Default::default(),
            coauthors: Default::default(),
            usage: Usage::default(),
        })?;
        let id = db.view(&p)?.attempts[k].result.clone().unwrap();
        if k == "east" {
            add(Action::Knowledge {
                note: Note {
                    title: "Proposed candidate rationale".into(),
                    text: "Check the platform clearance independently".into(),
                    alternatives: vec![],
                    links: vec![task(k), id.clone()],
                    evidence: vec![],
                },
            })?;
            let pending = db.view(&p)?;
            let note = &pending.knowledge[pending.note_order.last().unwrap()];
            assert_eq!(
                pending.decision_limit(note),
                Some(DecisionLimit::Provisional)
            );
            assert_eq!(db.search(&p, "clearance", 4096)?.len(), 1);
            assert!(db.decisions(&pending, "clearance", 4096)?.is_empty());
        }
        add(Action::Validate {
            candidate: id.clone(),
            checks: vec![Finding {
                failure: None,
                check: "scope".into(),
                proof: digest(&(k, 0)),
                passed: true,
            }],
        })?;
        for reviewer in &agents[1..] {
            add(Action::Review {
                candidate: id.clone(),
                reviewer: reviewer.clone(),
                blocking: false,
                approve: true,
                suggestion: None,
                reruns: vec![],
                evidence: "Checked that the departure hour agrees with the weekday timetable."
                    .into(),
            })?;
        }
        add(accept(&id))?;
        add(Action::Knowledge {
            note: Note {
                title: format!("Schedule for {k}"),
                text: format!("The {k} timetable matches the approved route."),
                alternatives: vec![],
                links: vec![task(k), id.clone()],
                evidence: vec![digest(&k)],
            },
        })?;
        accepted.insert(k.to_string(), id);
    }
    let before = db.view(&p)?;
    assert_eq!(db.decisions(&before, "timetable", 4096)?.len(), 4);
    assert_eq!(db.decisions(&before, "clearance", 4096)?.len(), 1);
    let reopen = || Action::Reopen {
        task: task("east"),
        round: 0,
        accepted: Some(accepted["east"].clone()),
        reason: "The departure station has changed".into(),
    };
    add(reopen())?;
    assert!(add(reopen()).is_err());
    assert!(add(accept(&accepted["guide"])).is_err());
    assert!(add(claim("guide", "retry")).is_err());
    for _ in 0..2 {
        let v = db.view(&p)?;
        assert_eq!(v.state(&v.tasks[&task("west")], now()), State::Completed);
        assert_eq!(v.state(&v.tasks[&task("east")], now()), State::Reopened);
        assert!(v.candidates[&accepted["east"]].reopened);
        for k in ["board", "guide"] {
            let t = &v.tasks[&task(k)];
            let c = &v.candidates[&accepted[k]];
            assert_eq!(v.state(t, now()), State::Blocked);
            assert_eq!(t.round, 1);
            assert!(t.accepted.is_none());
            assert_eq!(c.invalidated_by, Some(task("east")));
            assert!(!c.reopened && c.published);
            assert_eq!(c.gate(v.epoch, &v.spec), Gate::Stale);
            assert_eq!(c.reviews.len(), 2);
        }
        let hits = db.decisions(&v, "timetable", 4096)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Schedule for west");
        assert_eq!(db.search(&p, "timetable", 4096)?.len(), 4);
        assert!(db.decisions(&v, "clearance", 4096)?.is_empty());
        db.rebuild(&p)?;
    }
    Ok(())
}

#[test]
fn failed_import_leaves_no_partial_project_or_permissions() -> Result<()> {
    let tmp = tempdir()?;
    let db = Store::open(tmp.path().join("db"), Identity::generate())?;
    let spec = ProjectSpec::observe("Exercise", "Review passenger rules");
    let p = id();
    db.set_local("settings", &"previous")?;
    let settings = serde_json::to_vec("proposed")?;
    let inputs = [b"first".to_vec(), b"second".to_vec()];
    db.set_cache_limit(90);
    assert!(
        db.initialize(&p, spec.clone(), Some(&settings), &inputs, vec![])
            .is_err()
    );
    assert!(db.projects()?.is_empty());
    assert_eq!(db.cache_usage()?, 0);
    assert_eq!(db.local::<String>("settings")?.as_deref(), Some("previous"));
    db.set_cache_limit(4096);
    db.initialize(&p, spec, Some(&settings), &inputs, vec![memory("Exercise")])?;
    assert_eq!(db.local::<String>("settings")?.as_deref(), Some("proposed"));
    assert_eq!(db.object_ids(&p)?.len(), 2);
    assert_eq!(db.view(&p)?.knowledge.len(), 1);
    Ok(())
}

#[test]
fn organization_scopes_require_owner_and_fresh_recipients() -> Result<()> {
    let dir = tempdir()?;
    let key = Identity::generate();
    let path = dir.path().join("a");
    let a = Store::open(&path, key.clone())?;
    let b = Store::open(dir.path().join("b"), Identity::generate())?;
    let x = a.create(ProjectSpec::observe("Main line", "One"))?;
    let initial = a.audience()?.expected;
    let y = a.create(ProjectSpec::observe("Private plans", "Two"))?;
    assert!(a.announce(&initial, "Stale audience".into()).is_err());
    let before = a.audience()?.expected;
    let invite = a.invite(
        &x,
        Grant {
            device: b.identity().device(),
            role: Role::Maintainer,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    b.join(&key.id(), &invite)?;
    assert!(a.announce(&before, "Unseen recipient".into()).is_err());
    assert!(b.audience().is_err() && b.pause_owned(true).is_err());
    let z = b.create(ProjectSpec::observe("Another organization", "Separate"))?;
    let invite = b.invite(
        &z,
        Grant {
            device: a.identity().device(),
            role: Role::Maintainer,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    a.join(&b.identity().id(), &invite)?;
    a.ingest(&z, &b.records(&z, &b.record_ids(&z)?)?)?;
    let review = a.audience()?;
    assert_eq!(review.projects.len(), 2);
    assert_eq!(
        review
            .projects
            .iter()
            .find(|p| p.id == x)
            .unwrap()
            .members
            .len(),
        2
    );
    assert!(a.announce(&review.expected, " ".into()).is_err());
    assert!(a.view(&x)?.messages.is_empty() && a.view(&y)?.messages.is_empty());
    assert_eq!(
        a.announce(&review.expected, "Check station times".into())?
            .len(),
        2
    );
    assert!(a.announce(&review.expected, "Retry".into()).is_err());
    assert!(a.view(&z)?.messages.is_empty());
    assert_eq!(a.search(&y, "station", 4096)?.len(), 1);
    a.append(&x, Action::Pause { paused: true })?;
    assert_eq!(a.pause_owned(true)?.len(), 2);
    assert!(!a.view(&z)?.paused);
    let batch = a.records(&x, &a.record_ids(&x)?)?;
    let wire = serde_json::to_string(&batch)?;
    assert!(!wire.contains(&y) && !wire.contains("Private plans"));
    b.ingest(&x, &batch)?;
    let v = b.view(&x)?;
    assert!(v.paused && v.organization_paused && v.project_paused);
    assert_eq!(v.messages.len(), 1);
    assert!(v.messages[0].announcement);
    assert!(
        b.append(
            &x,
            Action::Announcement {
                text: "Spoof".into()
            }
        )
        .is_err()
    );
    assert!(
        b.append(&x, Action::OrganizationPause { paused: false })
            .is_err()
    );
    b.append(&x, Action::Pause { paused: false })?;
    assert!(b.view(&x)?.paused);
    drop(a);
    let a = Store::open(&path, key)?;
    let new = a.create(ProjectSpec::observe("New line", "Three"))?;
    assert!(a.view(&new)?.organization_paused);
    assert_eq!(a.pause_owned(false)?.len(), 3);
    for project in [&x, &y, &new] {
        a.rebuild(project)?;
    }
    let held = a.view(&x)?;
    assert!(held.paused && held.project_paused && !held.organization_paused);
    assert!(!a.view(&y)?.paused && !a.view(&new)?.paused);
    a.append(&x, Action::Pause { paused: false })?;
    assert!(!a.view(&x)?.paused);
    Ok(())
}

#[test]
fn late_claims_and_submissions_keep_the_original_git_basis() -> Result<()> {
    let dir = tempdir()?;
    let a = Store::open(dir.path().join("publisher"), Identity::generate())?;
    let b = Store::open(dir.path().join("worker"), Identity::generate())?;
    let mut spec = ProjectSpec::observe("Dispatch", "Independent rail improvements");
    spec.repos.push(Repository {
        name: "rail".into(),
        branch: "main".into(),
        remote: "org/rail".into(),
        revision: "a".repeat(40),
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
    let p = a.create(spec.clone())?;
    let invite = a.invite(
        &p,
        Grant {
            device: b.identity().device(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    b.join(&a.identity().id(), &invite)?;
    let profile = |store: &Store, n: usize| -> Result<Id> {
        let agent = Agent {
            generation: None,
            weight_license: None,
            node: store.identity().id(),
            provider: "local".into(),
            model: format!("model{n}"),
            family: format!("family{n}"),
            profile: Profile {
                personality: None,
                name: format!("Author{n}"),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
            capabilities: ["implement".into(), "review".into()].into(),
            context: 8192,
        };
        let id = agent.id();
        store.append(&p, Action::Profile { agent })?;
        Ok(id)
    };
    let agents = [
        profile(&a, 0)?,
        profile(&a, 1)?,
        profile(&a, 2)?,
        profile(&a, 3)?,
    ];
    let task = |k: &str| task_id("o", 1, k);
    a.append(
        &p,
        Action::Objective {
            id: "o".into(),
            title: "Update station signs".into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    a.append(
        &p,
        Action::Plan {
            objective: "o".into(),
            revision: 1,
            tasks: ["east", "west", "north", "south"]
                .iter()
                .map(|k| Work {
                    key: k.to_string(),
                    domain: "code".into(),
                    title: format!("Update {k} platform"),
                    criteria: vec![format!("Show {k} train times")],
                    depends: vec![],
                    needs: Needs::default(),
                    risk: Risk::Routine,
                })
                .collect(),
        },
    )?;
    let transfer = |src: &Store, dst: &Store| -> Result<()> {
        let mut batch = src.records(&p, &src.record_ids(&p)?)?;
        batch.reverse();
        dst.ingest(&p, &batch)?;
        dst.ingest(&p, &batch)?;
        Ok(())
    };
    let claim = |db: &Store, k: &str, attempt: &str, agent: &Id| -> Result<()> {
        let record = db.append(
            &p,
            Action::Claim {
                basis: None,
                task: task(k),
                agent: agent.clone(),
                attempt: attempt.into(),
                score: 100,
                until: now() + 180,
            },
        )?;
        assert!(matches!(
            record.value.action,
            Action::Claim { basis: Some(_), .. }
        ));
        db.append(
            &p,
            Action::Start {
                attempt: attempt.into(),
            },
        )?;
        Ok(())
    };
    let submit = |db: &Store, key: &str, rebased_from: Option<Id>| -> Result<Id> {
        db.append(
            &p,
            Action::Submit {
                rebased_from,
                attempt: key.into(),
                artifact: digest(key),
                changes: ["rail".into()].into(),
                coauthors: if key == "south" {
                    [agents[3].clone()].into()
                } else {
                    Default::default()
                },
                usage: Usage::default(),
            },
        )?;
        Ok(db.view(&p)?.attempts[key].result.clone().unwrap())
    };
    let approve = |k: &str| -> Result<Id> {
        claim(&a, k, k, &agents[0])?;
        let id = submit(&a, k, None)?;
        let finding = |n: usize| Finding {
            failure: None,
            proof: digest(&(k, n)),
            passed: true,
            check: "unit".into(),
        };
        a.append(
            &p,
            Action::Validate {
                candidate: id.clone(),
                checks: vec![finding(0)],
            },
        )?;
        for (i, reviewer) in agents.iter().enumerate().take(3).skip(1) {
            a.append(
                &p,
                Action::Review {
                    candidate: id.clone(),
                    reviewer: reviewer.clone(),
                    blocking: false,
                    approve: true,
                    evidence: format!("Observed the updated {k} schedule for every train."),
                    suggestion: None,
                    reruns: vec![finding(i)],
                },
            )?;
        }
        Ok(id)
    };
    let south = approve("south")?;
    let east = approve("east")?;
    transfer(&a, &b)?;
    let worker = profile(&b, 4)?;
    // These operations name the old tree but have higher Lamport times than
    // the publisher's concurrent adoption, forcing an interesting replay order.
    for i in 0..4 {
        b.append(&p, memory(&format!("offline {i}")))?;
    }
    claim(&b, "north", "north", &worker)?;
    claim(&b, "west", "west", &worker)?;
    let west = submit(&b, "west", None)?;
    let old = b.view(&p)?;
    assert!(old.active(&task("north"), now()).is_some());
    a.append(
        &p,
        Action::Adopt {
            candidate: east,
            commits: vec![ExternalCommit {
                repo: "rail".into(),
                base: "a".repeat(40),
                commit: "b".repeat(40),
                tree: "c".repeat(40),
            }],
        },
    )?;
    transfer(&b, &a)?;
    transfer(&a, &b)?;
    for db in [&a, &b] {
        db.rebuild(&p)?;
        let view = db.view(&p)?;
        assert!(view.conflicts.is_empty(), "{:?}", view.conflicts);
        assert_eq!(view.attempts["west"].result.as_deref(), Some(west.as_str()));
        assert_eq!(view.candidates[&west].spec, digest(&spec));
        assert_eq!(
            view.candidates[&west].gate(view.epoch, &view.spec),
            Gate::Stale
        );
        assert!(view.active(&task("north"), now()).is_none());
        assert_eq!(view.state(&view.tasks[&task("west")], now()), State::Ready);
        assert!(
            view.rebase_source(
                &west,
                &view.tasks[&task("west")],
                &worker,
                &digest(&view.spec)
            )
            .is_err()
        );
        assert!(
            db.append(
                &p,
                Action::Claim {
                    basis: Some(old.tasks[&task("north")].basis(&spec)),
                    task: task("north"),
                    attempt: "late".into(),
                    agent: worker.clone(),
                    score: 100,
                    until: now() + 180
                }
            )
            .is_err()
        );
    }
    claim(&a, "south", "updated", &agents[0])?;
    assert!(submit(&a, "updated", Some(west)).is_err());
    let fresh = submit(&a, "updated", Some(south.clone()))?;
    transfer(&a, &b)?;
    let view = b.view(&p)?;
    assert_eq!(digest(&view), digest(&a.view(&p)?));
    let new = &view.candidates[&fresh];
    assert_eq!(new.rebased_from.as_deref(), Some(south.as_str()));
    assert_eq!(new.authors, view.candidates[&south].authors);
    assert!(new.reviews.is_empty() && new.checks.is_empty() && !new.permit);
    assert_eq!(new.gate(view.epoch, &view.spec), Gate::Tests);
    Ok(())
}

#[test]
fn account_tokens_follow_dispatch_across_projects_and_do_not_reassign_old_work() -> Result<()> {
    let root = tempdir()?;
    let path = root.path().join("db");
    let identity = Identity::generate();
    let db = Store::open(&path, identity.clone())?;
    let p = db.create(ProjectSpec::observe("First", "Work"))?;
    let q = db.create(ProjectSpec::observe("Second", "Work"))?;
    let before = db.record_ids(&p)?;
    let sample = ModelUsage {
        agent: id(),
        model: "test-small".into(),
        provider: "cursor".into(),
        activity: "Planning".into(),
        input: 60,
        output: 15,
        ..Default::default()
    };
    db.record_generation(&p, sample.clone())?;
    db.record_dispatch(&p, sample.clone(), Some("one"))?;
    db.record_dispatch(&q, sample.clone(), Some("one"))?;
    db.record_dispatch(
        &q,
        ModelUsage {
            agent: id(),
            model: "test-large".into(),
            activity: "Reviewing".into(),
            unreported: 1,
            input: 0,
            output: 0,
            interruptions: 1,
            ..sample.clone()
        },
        Some("one"),
    )?;
    db.record_dispatch(&p, sample.clone(), Some("one.more"))?;
    assert!(db.record_dispatch(&p, sample.clone(), Some("*")).is_err());
    assert!(db.account_usage("one*").is_err());
    assert!(
        db.record_dispatch(
            &p,
            ModelUsage {
                provider: "local".into(),
                ..sample
            },
            Some("one")
        )
        .is_err()
    );
    assert_eq!(db.generation_stats(&p)?[0].calls, 3);
    assert_eq!(db.record_ids(&p)?, before);
    drop(db);
    let db = Store::open(&path, identity)?;
    let one = db.account_usage("one")?;
    assert_eq!(one.models.len(), 2);
    assert_eq!(one.tokens.calls, 3);
    assert_eq!(one.tokens.unreported, 1);
    assert_eq!((one.tokens.input, one.tokens.output), (120, 30));
    assert!(one.tokens.since > 0 && one.tokens.since <= one.tokens.updated);
    let other = db.account_usage("one.more")?;
    assert_eq!(
        (other.tokens.calls, other.tokens.input, other.tokens.output),
        (1, 60, 15)
    );
    assert_eq!(db.account_usage("other")?.tokens, TokenTotals::default());
    assert_eq!(db.allowance("one")?, Allowance::default());
    Ok(())
}
