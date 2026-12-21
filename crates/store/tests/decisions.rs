use anyhow::Result;
use kithrail_core::*;
use kithrail_identity::Identity;
use kithrail_store::Store;

fn plan(name: &str) -> (Action, Note) {
    let work = Work {
        key: "route".into(),
        domain: "code".into(),
        title: format!("Compute the {name} route"),
        risk: Risk::Routine,
        criteria: vec!["The route reaches all stations".into()],
        depends: vec![],
        needs: Needs::default(),
    };
    let action = Action::Plan {
        objective: "rail".into(),
        revision: 1,
        tasks: vec![work],
    };
    let note = Note {
        title: format!("Selected route through {name}"),
        text: format!("Use the timetable to plan transfers in {name}"),
        evidence: vec![],
        alternatives: vec![],
        links: vec![task_id("rail", 1, "route")],
    };
    (action, note)
}

fn objective(db: &Store, project: &str) -> Result<()> {
    db.append(
        project,
        Action::Objective {
            id: "rail".into(),
            title: "Connect every station".into(),
            revision: 1,
            priority: Priority::Directed,
        },
    )?;
    Ok(())
}

#[test]
fn bad_explanation_rolls_back_the_signed_action_and_its_indexes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = Identity::generate();
    let db = Store::open(dir.path().join("db"), key.clone())?;
    let project = db.create(ProjectSpec::observe("Decisions", "Plan a line"))?;
    objective(&db, &project)?;
    let before = db.record_ids(&project)?;
    let (action, mut note) = plan("East");
    note.text.clear();
    let error = db.append_decision(&project, action, note).unwrap_err();
    assert!(error.to_string().contains("invalid knowledge"));
    drop(db);
    let db = Store::open(dir.path().join("db"), key.clone())?;
    assert_eq!(db.record_ids(&project)?, before);
    assert!(!db.view(&project)?.objectives["rail"].planned);
    assert!(db.view(&project)?.tasks.is_empty());
    assert!(db.search(&project, "East", 4096)?.is_empty());

    let (action, note) = plan("East");
    let (decision, why) = db.append_decision(&project, action, note)?;
    assert_eq!(why.value.parents, vec![decision.hash()]);
    assert_eq!(why.value.seq, decision.value.seq + 1);
    drop(db);
    let db = Store::open(dir.path().join("db"), key)?;
    db.rebuild(&project)?;
    let view = db.view(&project)?;
    assert!(view.objectives["rail"].planned);
    assert!(view.knowledge[&why.hash()].links.contains(&decision.hash()));
    assert_eq!(db.record_ids(&project)?.len(), before.len() + 2);
    assert_eq!(db.decisions(&view, "East", 4096)?[0].id, why.hash());
    db.append(
        &project,
        Action::Objective {
            id: "rail".into(),
            title: "Connect the central stations first".into(),
            revision: 2,
            priority: Priority::Directed,
        },
    )?;
    let revised = db.view(&project)?;
    assert_eq!(
        revised.decision_limit(&revised.knowledge[&why.hash()]),
        Some(DecisionLimit::Historical("The objective was revised"))
    );
    assert!(db.decisions(&revised, "East", 4096)?.is_empty());
    assert_eq!(db.search(&project, "East", 4096)?.len(), 1);
    Ok(())
}

#[test]
fn competing_explanations_remain_auditable_but_only_the_winner_guides_generation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = Store::open(dir.path().join("owner"), Identity::generate())?;
    let b = Store::open(dir.path().join("worker"), Identity::generate())?;
    let project = a.create(ProjectSpec::observe("Decisions", "Plan a line"))?;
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
    objective(&a, &project)?;
    b.ingest(&project, &a.records(&project, &a.record_ids(&project)?)?)?;

    // Both authors initially see an unplanned objective and use the same task key.
    let (action, note) = plan("East");
    let (east, east_note) = a.append_decision(&project, action, note)?;
    let (action, note) = plan("West");
    let (west, west_note) = b.append_decision(&project, action, note)?;
    a.ingest(&project, std::slice::from_ref(&west_note))?;
    assert_eq!(a.view(&project)?.knowledge.len(), 1);
    assert!(a.search(&project, "West", 4096)?.is_empty());
    a.ingest(&project, &[west_note, west])?;
    b.ingest(&project, &[east_note, east])?;
    a.rebuild(&project)?;
    let v = a.view(&project)?;
    assert_eq!(digest(&v), digest(&b.view(&project)?));
    assert_eq!(v.conflicts.len(), 1);
    assert_eq!(v.knowledge.len(), 2);
    assert_eq!(a.search(&project, "timetable", 4096)?.len(), 2);
    assert_eq!(b.search_notes(&v, "timetable", 4096)?.len(), 2);
    let visible = b.decisions(&v, "timetable", 4096)?;
    assert_eq!(visible.len(), 1);
    let title = &v.tasks[&task_id("rail", 1, "route")].work.title;
    assert!(visible[0].title.ends_with(if title.contains("East") {
        "East"
    } else {
        "West"
    }));
    Ok(())
}

#[test]
fn busy_discussion_cannot_evict_a_relevant_decision_from_model_context() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("db"), Identity::generate())?;
    let project = db.create(ProjectSpec::observe("Crossing", "Provide safe timetables"))?;
    let conclusion = db.append(&project, Action::Knowledge {
        note: Note {
            title: "Transfer time".into(),
            text: "Allow at least ten minutes for a passenger to change at the main junction during the morning rush.".into(),
            evidence:vec![], links:vec![], alternatives:vec![],
        }
    })?;
    for i in 0..160 {
        db.append(
            &project,
            Action::Message {
                channel: Channel::Project,
                agent: None,
                text: format!("Junction junction junction {i}"),
            },
        )?;
    }
    let view = db.view(&project)?;
    let start = std::time::Instant::now();
    let context = db.decisions(&view, "junction", 4096)?;
    println!(
        "{} current decisions in {} us after 160 matching messages",
        context.len(),
        start.elapsed().as_micros()
    );
    assert_eq!(context.len(), 1);
    assert_eq!(context[0].id, conclusion.hash());
    assert_eq!(
        db.search_notes(&view, "junction", 4096)?[0].id,
        conclusion.hash()
    );
    assert!(db.decisions(&view, "junction", 8)?.is_empty());
    let general = db.search(&project, "junction", 4096)?;
    assert!(general.len() <= 30 && general.iter().any(|hit| hit.title == "Project discussion"));
    Ok(())
}

fn decision(title: &str) -> Action {
    Action::Knowledge {
        note: Note {
            title: title.to_owned(),
            text: format!("Archive the transfer record for {title}"),
            evidence: vec![],
            alternatives: vec![],
            links: vec![],
        },
    }
}

fn invite_writer(a: &Store, b: &Store, project: &str) -> Result<()> {
    let invite = a.invite(
        project,
        Grant {
            device: b.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    b.join(&a.identity().id(), &invite)?;
    b.ingest(project, &a.records(project, &a.record_ids(project)?)?)?;
    Ok(())
}

#[test]
fn concurrent_notes_preserve_frontiers_search_order_and_all_evidence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = Store::open(dir.path().join("owner"), Identity::generate())?;
    let b = Store::open(dir.path().join("worker"), Identity::generate())?;
    let project = a.create(ProjectSpec::observe("Crossing", "Agree on transfers"))?;
    a.append(&project, decision("Earlier epoch"))?;
    invite_writer(&a, &b, &project)?;
    for i in 0..64 {
        a.append(&project, decision(&format!("Shared record {i}")))?;
    }
    b.ingest(&project, &a.records(&project, &a.record_ids(&project)?)?)?;
    let started = std::time::Instant::now();
    for i in 0..16 {
        let a1 = a.append(&project, decision(&format!("Oakland {i}")))?;
        let b1 = b.append(&project, decision(&format!("Berkeley {i}")))?;
        let b2 = b.append(&project, decision(&format!("Richmond {i}")))?;
        let b_hash = b2.hash();
        let pair = [b1, b2];
        assert_eq!(a.ingest(&project, &pair)?, 2);
        assert_eq!(a.ingest(&project, &pair)?, 0);
        b.ingest(&project, std::slice::from_ref(&a1))?;
        assert_eq!(digest(&a.view(&project)?), digest(&b.view(&project)?));
        let next = a.append(&project, decision(&format!("Hayward {i}")))?;
        let mut tips = vec![a1.hash(), b_hash];
        tips.sort();
        assert_eq!(next.value.parents, tips);
        b.ingest(&project, &[next])?;
    }
    println!(
        "16 concurrent rounds in {} ms",
        started.elapsed().as_millis()
    );
    let before = a.view(&project)?;
    assert_eq!(before.knowledge.len(), 129);
    assert_eq!(before.note_order.len(), before.knowledge.len());
    assert!(before.conflicts.is_empty());
    assert_eq!(a.pending(&project)?, 0);
    let hits = a.search_notes(&before, "Berkeley", 64 * 1024)?;
    assert_eq!(hits.len(), 16);
    for store in [&a, &b] {
        assert_eq!(digest(&before), digest(&store.view(&project)?));
        store.rebuild(&project)?;
        let rebuilt = store.view(&project)?;
        assert_eq!(digest(&before), digest(&rebuilt));
        assert_eq!(
            digest(&hits),
            digest(&store.search_notes(&rebuilt, "Berkeley", 64 * 1024)?)
        );
    }
    Ok(())
}

#[test]
fn a_parallel_note_must_prove_its_author_sequence_and_parent_clock() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let a = Store::open(dir.path().join("owner"), Identity::generate())?;
    let b = Store::open(dir.path().join("worker"), Identity::generate())?;
    let project = a.create(ProjectSpec::observe("Crossing", "Verify decisions"))?;
    invite_writer(&a, &b, &project)?;
    let left = a.append(&project, decision("Local branch"))?;
    let first = b.append(&project, decision("Other branch"))?;
    a.ingest(&project, std::slice::from_ref(&first))?;
    // This signature and local sequence number are legitimate. The author
    // claims a predecessor on a different branch without its own prior event.
    let mut bad = first.value.clone();
    bad.action = decision("Unproven");
    bad.parents = vec![left.hash()];
    bad.lamport = left.value.lamport + 1;
    bad.seq += 1;
    let unproven = b.identity().sign("event", bad);
    a.ingest(&project, std::slice::from_ref(&unproven))?;
    let view = a.view(&project)?;
    assert_eq!(view.knowledge.len(), 2);
    assert!(view.conflicts.contains_key(&unproven.hash()));
    assert!(a.search_notes(&view, "Unproven", 8192)?.is_empty());

    // On a separate clean view, the correct predecessor cannot justify
    // an arbitrary Lamport time.
    b.ingest(&project, &[left])?;
    let mut jumped = first.value.clone();
    jumped.action = decision("Clock jump");
    jumped.seq += 1;
    jumped.parents = vec![first.hash()];
    jumped.lamport += 2;
    let jumped = b.identity().sign("event", jumped);
    b.ingest(&project, std::slice::from_ref(&jumped))?;
    assert!(b.view(&project)?.conflicts.contains_key(&jumped.hash()));
    for db in [&a, &b] {
        let current = db.view(&project)?;
        db.rebuild(&project)?;
        assert_eq!(digest(&current), digest(&db.view(&project)?));
    }
    Ok(())
}

#[test]
fn partial_three_writer_history_replays_identically_after_restart_and_equivocation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("owner");
    let identity = Identity::generate();
    let a = Store::open(&path, identity.clone())?;
    let b = Store::open(dir.path().join("north"), Identity::generate())?;
    let c = Store::open(dir.path().join("south"), Identity::generate())?;
    let project = a.create(ProjectSpec::observe("Interchange", "Check every branch"))?;
    invite_writer(&a, &b, &project)?;
    invite_writer(&a, &c, &project)?;
    b.update(&project, &a.charter(&project)?)?;
    let local = a.append(&project, decision("Central"))?;
    let north = b.append(&project, decision("North"))?;
    let south = c.append(&project, decision("South"))?;
    let later = c.append(&project, decision("Later"))?;
    // A rejected batch cannot insert even the valid prefix into history or FTS.
    let mut forged = south.clone();
    forged.value.action = decision("Forgery");
    assert!(a.ingest(&project, &[north.clone(), forged]).is_err());
    assert_eq!(a.view(&project)?.note_order, [local.hash()]);
    assert!(a.search(&project, "North", 1024)?.is_empty());
    a.ingest(&project, &[later.clone(), north.clone()])?;
    assert_eq!(a.pending(&project)?, 1);
    assert_eq!(a.view(&project)?.knowledge.len(), 2);
    assert!(a.search(&project, "Later", 1024)?.is_empty());
    drop(a);

    let a = Store::open(&path, identity)?;
    a.ingest(&project, &[south.clone(), later.clone()])?;
    assert_eq!(a.pending(&project)?, 0);
    // The same events arrive on time and in different orders at the peers.
    b.ingest(&project, &[south.clone(), local.clone(), later.clone()])?;
    c.ingest(&project, &[north.clone(), local.clone()])?;
    let joined = a.append(&project, decision("All branches"))?;
    let mut tips = vec![north.hash(), later.hash(), local.hash()];
    tips.sort();
    assert_eq!(joined.value.parents, tips);
    for db in [&a, &b, &c] {
        db.ingest(&project, std::slice::from_ref(&joined))?;
        let state = db.view(&project)?;
        assert_eq!(state.note_order.len(), 5);
        assert_eq!(digest(&state), digest(&a.view(&project)?));
        db.rebuild(&project)?;
        assert_eq!(digest(&state), digest(&db.view(&project)?));
    }

    // A second signed version of the same author sequence forces
    // deterministic replay. Only one alternative can guide future work.
    let mut alternative = north.value;
    alternative.action = decision("Rival");
    let competitor = b.identity().sign("event", alternative);
    for db in [&a, &b, &c] {
        db.ingest(&project, std::slice::from_ref(&competitor))?;
        let accepted = db.view(&project)?;
        assert_eq!(accepted.conflicts.len(), 1);
        assert_eq!(db.search_notes(&accepted, "North Rival", 8192)?.len(), 1);
        let pending = db.pending(&project)?;
        assert_eq!(digest(&accepted), digest(&a.view(&project)?));
        db.rebuild(&project)?;
        assert_eq!(digest(&accepted), digest(&db.view(&project)?));
        assert_eq!(pending, db.pending(&project)?);
    }
    Ok(())
}
