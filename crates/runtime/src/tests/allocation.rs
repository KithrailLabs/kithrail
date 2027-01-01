use super::*;
use kithrail_scheduler::{
    WorkStep,
    focus::{Mode, Policy as Preferences},
};
use kithrail_sync::ActivityHint;
use std::time::Instant;

fn plan(project: &str, id: &str, kind: Priority) -> (DispatchRank, Job) {
    let o = Objective {
        id: id.into(),
        title: "Plan a test for a timetable".into(),
        priority: kind,
        revision: 1,
        created: 100,
        planned: false,
    };
    (
        DispatchRank::work(&o, 100, WorkStep::Plan { preferred: true }),
        Job {
            key: format!("{project}/plan/{id}/1"),
            project: project.into(),
            task: None,
            agent: Some("local".into()),
            epoch: 1,
            spec: "spec".into(),
            start: 100,
            op: Operation::Plan {
                objective: id.into(),
                revision: 1,
            },
            token: CancellationToken::new(),
            provider: None,
        },
    )
}

fn help(project: &str, message: &str, binding: Binding) -> (DispatchRank, Job) {
    let (mut rank, mut job) = plan(project, "request", Priority::Directed);
    if let DispatchRank::Work { step, .. } = &mut rank {
        *step = WorkStep::Assist;
    }
    job.task = Some("draft".into());
    job.key = format!("{project}/assist/{message}");
    job.agent = Some(binding.id.clone());
    job.op = Operation::Assist {
        message: message.into(),
    };
    job.provider = Some(Arc::new(PendingUse(binding)));
    (rank, job)
}

#[test]
fn assistance_notice_follows_the_selected_helper_and_project() {
    let helper = coverage::included("a", "dual", &["assist", "review"]);
    let (_, mut job) = help("a", "query", helper);
    let path = kithrail_scheduler::ReviewPath {
        eligible: 1,
        required: 2,
        groups: false,
        validator: true,
        families: true,
        adjusted: false,
    };
    let mut gaps = Map::from([(
        "a".into(),
        Map::from([("draft".into(), Map::from([("dual".into(), path)]))]),
    )]);
    let note = workflow::assistance_notice(&job, &gaps).unwrap();
    assert!(note.contains("1 of 2 required independent reviewers"));
    assert!(!note.contains("validator") && !note.contains("families"));
    let path = gaps
        .get_mut("a")
        .unwrap()
        .get_mut("draft")
        .unwrap()
        .get_mut("dual")
        .unwrap();
    path.groups = true;
    path.required = 3;
    path.families = false;
    path.validator = false;
    let note = workflow::assistance_notice(&job, &gaps).unwrap();
    assert!(note.contains("1 of 3 required independent operator groups"));
    assert!(note.contains("validator") && note.contains("two model families"));
    job.project = "b".into();
    assert!(workflow::assistance_notice(&job, &gaps).is_none());
    job.project = "a".into();
    job.task = Some("other".into());
    assert!(workflow::assistance_notice(&job, &gaps).is_none());
    job.task = Some("draft".into());
    job.agent = Some("helper".into());
    assert!(workflow::assistance_notice(&job, &gaps).is_none());
    job.agent = Some("dual".into());
    job.op = Operation::Review {
        candidate: "id".into(),
    };
    assert!(workflow::assistance_notice(&job, &gaps).is_none());
}

#[test]
fn assistance_preserves_rank_and_billing_within_one_request() {
    let first = coverage::included("a", "dual", &["assist", "review"]);
    let safe = coverage::sibling(&first, "safe");
    let next = coverage::sibling(&first, "next");
    let mut different = safe.clone();
    if let Payment::Included { account, .. } = &mut different.payment {
        *account = "other".into();
    }
    let mut metered = safe.clone();
    metered.payment = Payment::HardCap {
        account: "metered".into(),
        ceiling_micros: 10,
        calls_per_statement: 1,
        non_reloading: true,
        expires: now() + 3600,
    };
    let preferences = Map::from([(
        "a".into(),
        Map::from([("draft".into(), ["safe".into(), "next".into()].into())]),
    )]);
    let choose = |jobs: &[(DispatchRank, Job)]| {
        workflow::preferred_assistant(jobs, 0, &preferences).unwrap_or(0)
    };
    let mut choices = vec![
        help("a", "query", first.clone()),
        help("b", "query", safe.clone()),
        help("a", "mention", safe.clone()),
        help("a", "query", different),
        help("a", "query", metered.clone()),
    ];
    // A missing or busy alternative, a different task, or another payment
    // route must not displace the original eligible worker.
    assert_eq!(choose(&choices), 0);
    choices.push(help("a", "query", safe));
    choices.push(help("a", "query", next));
    assert_eq!(choose(&choices), 5);
    assert_eq!(choose(&choices[5..]), 0);
    let mut paid = metered.clone();
    paid.id = first.id;
    assert_eq!(
        choose(&[help("a", "query", paid), help("a", "query", metered)]),
        0
    );
}

/// For the existing guest handoff fixture. The named responder will
/// already be a coauthor after the first reply. The new dual-role agent
/// normally ranks ahead of it, but is one of only two remaining reviewers.
pub(super) fn register_panel(rt: &Runtime, p: &str) -> Result<Vec<Id>> {
    let mut settings = rt.settings();
    let mut panel = Vec::new();
    let mut scripts = Map::<Arc<dyn Provider>>::new();
    for (model, roles) in [
        ("qwen3-1.7b-q8", &["assist", "review"][..]),
        ("qwen3-4b-q4", &["review"][..]),
    ] {
        let mut binding = local(p, roles);
        binding.id = model.into();
        binding.model = model.into();
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.model = model.into();
            worker
                .weights
                .set_file_name(format!("{model}-test-only.gguf"));
        }
        coverage::register(&rt.db, p, &settings.projects[p], &binding)?;
        let id = workflow::identity(&rt.db.identity().id(), &binding);
        if roles.contains(&"assist") {
            let (_, mut job) = help(p, "history", binding.clone());
            job.agent = Some(id.clone());
            for _ in 0..8 {
                rt.record_check(&job, routing::Check::Assist, true);
            }
        }
        panel.push(id);
        settings
            .bindings
            .insert(binding.id.clone(), binding.clone());
        scripts.insert(
            binding.id.clone(),
            Arc::new(Scripted {
                binding,
                name: "Fixture Worker".into(),
            }),
        );
    }
    rt.configure(settings)?;
    rt.state.lock().adapters.extend(scripts);
    Ok(panel)
}

#[tokio::test]
async fn only_successful_starts_spend_focus_and_balances_survive_a_restart() -> Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("node.sqlite");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let a = db.create(project())?;
    let b = db.create(ProjectSpec::observe(
        "Library",
        "Manage a library of publications.",
    ))?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let before = rt.control(Control::ProjectFocus { preview: None }).await?;
    let initial = before["expected"].as_str().unwrap().to_owned();
    let policy = Preferences {
        projects: Mode::Weighted {
            shares: Map::from([(a.clone(), 2), (b.clone(), 1)]),
        },
        ..Default::default()
    };
    let draft = rt
        .control(Control::ProjectFocus {
            preview: Some(policy.clone()),
        })
        .await?;
    assert_eq!(draft["policy"]["projects"]["mode"], "weighted");
    assert_eq!(draft["expected"], initial);
    assert_eq!(
        rt.project_focus(None)?["policy"]["projects"]["mode"],
        "dynamic"
    );
    let changed = rt
        .control(Control::SetProjectFocus {
            expected: initial.clone(),
            policy: policy.clone(),
        })
        .await?;
    assert_ne!(changed["expected"], initial);
    assert!(rt.set_focus(initial, Preferences::default()).is_err());
    assert!(rt.settings().projects.is_empty());
    assert!(!rt.settings().contribution.enabled);
    let jobs = [
        plan(&a, "first", Priority::Directed),
        plan(&b, "second", Priority::Directed),
    ];
    let coverage = focus::Coverage::default();
    {
        let mut state = rt.state.lock();
        // Simulate a failed reservation, then retry against the same balances.
        let select = || state.focus.select("node", 100, &coverage, &jobs).unwrap();
        assert_eq!(select().index, 0);
        assert!(state.last_focus.is_none());
        let retry = select();
        assert_eq!(retry.index, 0);
        state.record_pick(&db, retry)?;
        assert_eq!(
            state
                .focus
                .select("node", 100, &coverage, &jobs)
                .unwrap()
                .index,
            1
        );
    }
    let dashboard = rt.dashboard(None)?;
    let last = &dashboard["project_focus"]["last"];
    assert_eq!(last["project"], a);
    assert_eq!(last["kind"], "directed");
    assert_eq!(last["step"], "Planning");
    assert!(
        last["project_share"]
            .as_f64()
            .is_some_and(|share| (share - 2.0 / 3.0).abs() < 1e-8)
    );
    drop(rt);
    drop(db);
    let rt = Runtime::new(Store::open(path, who)?, home.path().into(), None)?;
    let mut restricted = policy.clone();
    restricted.projects = Mode::Full {
        project: "unrelated".into(),
    };
    assert!(rt.set_focus(policy.revision(), restricted).is_err());
    assert_eq!(
        rt.state
            .lock()
            .focus
            .select("node", 100, &coverage, &jobs)
            .unwrap()
            .index,
        1
    );
    // Switching scope stops future starts only.
    rt.state
        .lock()
        .jobs
        .insert(jobs[0].1.key.clone(), jobs[0].1.clone());
    let mut full = policy.clone();
    full.projects = Mode::Full { project: b.clone() };
    rt.set_focus(policy.revision(), full.clone())?;
    assert!(!jobs[0].1.token.is_cancelled());
    let state = rt.state.lock();
    assert_eq!(state.focus.policy, full);
    assert_eq!(
        state
            .focus
            .select("node", 100, &coverage, &jobs)
            .unwrap()
            .index,
        1
    );
    assert!(
        state
            .focus
            .select("node", 100, &coverage, &jobs[..1])
            .is_none()
    );
    assert!(state.last_focus.is_none());
    assert!(rt.db.view(&a)?.objectives.is_empty());
    Ok(())
}

#[test]
fn bid_multiplicity_and_special_jobs_do_not_inflate_project_demand() {
    let focus = focus::Focus::default();
    let coverage = focus::Coverage::default();
    let mut jobs = vec![plan("one", "idea", Priority::Directed); 20];
    jobs.push(plan("two", "idea", Priority::Directed));
    jobs.push(plan("two", "more", Priority::Directed));
    assert_eq!(
        focus.select("node", 100, &coverage, &jobs).unwrap().index,
        20
    );
    jobs.push(plan("one", "fix", Priority::Critical));
    assert_eq!(
        focus.select("node", 100, &coverage, &jobs).unwrap().index,
        22
    );
    // Even when an ordinary bid comes before it in a partial list, an
    // eligible critical job gets the slot. Ranking happens inside the queue.
    let mut discover = plan("one", "inspect", Priority::Improvement);
    discover.0 = DispatchRank::Discover;
    discover.1.op = Operation::Discover {
        basis: "basis".into(),
    };
    assert_eq!(
        focus
            .select(
                "node",
                100,
                &coverage,
                &[plan("two", "idea", Priority::Evolution), discover]
            )
            .unwrap()
            .index,
        0
    );
}

#[tokio::test]
async fn coverage_counts_each_active_agent_once_and_expires_with_its_lease() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.sqlite"), Identity::generate())?;
    let spec = project();
    let id = db.create(spec.clone())?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let agent = prompts::agent(
        &local(&id, &["implement"]),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    db.append(
        &id,
        Action::Profile {
            agent: agent.clone(),
        },
    )?;
    let title = "Write a short timetable for the Orchard route";
    db.append(
        &id,
        Action::Objective {
            id: "travel".into(),
            title: title.into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    db.append(
        &id,
        Action::Plan {
            objective: "travel".into(),
            revision: 1,
            tasks: prompts::rule_plan(title, &prompts::rules(title), &spec)?,
        },
    )?;
    let task = db.view(&id)?.tasks.keys().next().unwrap().clone();
    let until = now() + 300;
    db.append(
        &id,
        Action::Claim {
            basis: None,
            task: task.clone(),
            attempt: "attempt".into(),
            agent: agent.id(),
            score: 1000,
            until,
        },
    )?;
    let view = db.view(&id)?;
    let mut job = plan(&id, "travel", Priority::Directed).1;
    job.task = Some(task);
    job.agent = Some(agent.id());
    job.op = Operation::Implement {
        attempt: "attempt".into(),
        score: 1000,
    };
    let jobs = Map::from([(job.key.clone(), job)]);
    for (at, running, expected) in [
        (until - 1, &jobs, 1),
        (until - 1, &Map::new(), 1),
        (until, &Map::new(), 0),
    ] {
        let mut preview = focus::Preview::default();
        preview.observe(
            &view,
            &Preferences::default(),
            running,
            &Default::default(),
            at,
            None,
        );
        let report = preview.report("node", focus::Focus::default(), None);
        assert_eq!(report["queues"][&id]["active"], expected);
        assert_eq!(
            report["queues"][&id]["queues"]["directed"]["active"],
            expected
        );
        assert_eq!(
            report["queues"][&id]["queues"]["directed"]["waiting"],
            1 - expected
        );
    }
    let snapshot = rt.dashboard(Some(&id))?;
    assert_eq!(snapshot["project_focus"]["queues"][&id]["active"], 1);

    // A signed lease counts toward allocation even when live status is
    // unavailable. The display requires a fresh, authorized report as well.
    let policy = db.charter(&id)?;
    let report = |v: &View, hints, seen| {
        let mut link = Link {
            project: id.clone(),
            endpoint: db.identity().device().endpoint,
            online: true,
            last_sync: now(),
            ..Default::default()
        };
        link.offers.update(seen, hints);
        coordination::Peers::read(&Map::from([("peer".into(), link)]), v, policy.current())
            .activity(v, policy.current())
    };
    let hint = started(&view, &jobs.values().next().unwrap().op, &agent.id());
    assert!(
        report(&view, vec![hint.clone()], Instant::now())
            .reports
            .is_empty()
    );
    db.append(
        &id,
        Action::Start {
            attempt: "attempt".into(),
        },
    )?;
    let running = db.view(&id)?;
    let live = report(&running, vec![hint.clone()], Instant::now());
    assert_eq!(live.reports.len(), 1);
    assert!(live.agents.is_empty());
    let shown = serde_json::to_value(live.reports)?;
    assert_eq!(shown[0]["label"], "Implementing");
    assert_eq!(shown[0]["agent"], agent.id());
    assert!(report(&running, vec![], Instant::now()).reports.is_empty());
    assert!(
        report(
            &running,
            vec![hint.clone()],
            Instant::now() - Duration::from_secs(36)
        )
        .reports
        .is_empty()
    );
    let mut other = hint.clone();
    other.agent = Some(digest("other"));
    assert!(
        report(&running, vec![other], Instant::now())
            .reports
            .is_empty()
    );
    let mut older = hint;
    older.step = digest("other attempt");
    assert!(
        report(&running, vec![older], Instant::now())
            .reports
            .is_empty()
    );
    Ok(())
}

// Sign and exchange real registrations, then inject the transient work hints
// locally. No network, provider or execution environment is needed.
fn join_peer(db: &Store, dir: &Path, project: &str) -> Result<(Link, Vec<Id>)> {
    let peer = Store::open(dir.join("peer.sqlite"), Identity::generate())?;
    let device = peer.identity().device();
    let invitation = db.invite(
        project,
        Grant {
            device: device.clone(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    peer.join(&db.identity().id(), &invitation)?;
    peer.ingest(project, &db.records(project, &db.record_ids(project)?)?)?;
    let mut ids = Vec::new();
    for model in ["qwen3-0.6b-q8", "qwen3-1.7b-q8", "qwen3-4b-q4"] {
        let mut binding = local(project, &["plan", "review"]);
        binding.model = model.into();
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.model = model.into();
        }
        ids.push(persistence::profile(&peer, project, &binding)?);
    }
    db.ingest(project, &peer.records(project, &peer.record_ids(project)?)?)?;
    Ok((
        Link {
            project: project.into(),
            endpoint: device.endpoint,
            online: true,
            last_sync: now(),
            ..Default::default()
        },
        ids,
    ))
}

fn started(view: &View, op: &Operation, agent: &Id) -> ActivityHint {
    ActivityHint {
        step: digest(&(
            "activity/v1",
            &view.project,
            view.epoch,
            digest(&view.spec),
            op,
        )),
        agent: Some(agent.clone()),
        started: true,
    }
}

#[tokio::test]
async fn active_peer_planners_share_focus_with_uncovered_projects() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("local.sqlite"), Identity::generate())?;
    let a = db.create(project())?;
    let b = db.create(ProjectSpec::observe("Library", "Organize books by topic"))?;
    let (mut link, ids) = join_peer(&db, dir.path(), &a)?;
    let mut choices = Vec::new();
    for (project, total, taken) in [(&a, 23, 3), (&b, 10, 0)] {
        for i in 0..total {
            let id = format!("item-{i}");
            db.append(
                project,
                Action::Objective {
                    id: id.clone(),
                    title: format!("Document timetable section {i}"),
                    revision: 1,
                    priority: Priority::Directed,
                },
            )?;
            if i >= taken {
                choices.push(plan(project, &id, Priority::Directed));
            }
        }
    }
    let view = db.view(&a)?;
    let hints = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            started(
                &view,
                &plan(&a, &format!("item-{i}"), Priority::Directed).1.op,
                id,
            )
        })
        .collect::<Vec<_>>();
    link.offers.update(Instant::now(), hints.clone());
    let rt = Runtime::new(db.clone(), dir.path().into(), None)?;
    {
        let mut state = rt.state.lock();
        for id in [&a, &b] {
            state
                .settings
                .projects
                .insert(id.clone(), Assignment::new(db.view(id)?.spec));
        }
        state.links.insert("peer".into(), link.clone());
    }
    let charter = db.charter(&a)?;
    let policy = charter.current();
    let observed =
        coordination::Peers::read(&rt.state.lock().links, &view, policy).activity(&view, policy);
    let activity = |link: &Link, view: &View, policy: &Policy| {
        coordination::Peers::read(&Map::from([("peer".into(), link.clone())]), view, policy)
            .activity(view, policy)
    };
    let mut offline = link.clone();
    offline.online = false;
    assert!(activity(&offline, &view, policy).agents.is_empty());
    let mut stale = link.clone();
    stale.offers = Default::default();
    stale
        .offers
        .update(Instant::now() - Duration::from_secs(60), hints.clone());
    assert!(activity(&stale, &view, policy).agents.is_empty());
    let mut paused = view.clone();
    paused.paused = true;
    assert!(activity(&link, &paused, policy).agents.is_empty());
    let remote = &view.agents[&ids[0]].node;
    let mut restricted = policy.clone();
    restricted.grants.get_mut(remote).unwrap().trusted = false;
    assert!(activity(&link, &view, &restricted).agents.is_empty());
    restricted.grants.remove(remote);
    assert!(activity(&link, &view, &restricted).agents.is_empty());
    let mut newer = view.clone();
    newer
        .retired_agents
        .insert(ids[0].clone(), digest("retired"));
    newer.objectives.get_mut("item-1").unwrap().revision += 1;
    assert_eq!(activity(&link, &newer, policy).agents.len(), 1);
    let mut coverage = focus::Coverage::default();
    coverage.observe(&view, &Map::new(), &observed, now());
    let pick = focus::Focus::default()
        .select("local", 100, &coverage, &choices)
        .unwrap();
    assert_eq!(choices[pick.index].1.project, b);
    let snapshot = rt.dashboard(Some(&a))?;
    assert_eq!(snapshot["peer_work"].as_array().unwrap().len(), 3);
    let report = rt.project_focus(None)?;
    assert_eq!(report["queues"], snapshot["project_focus"]["queues"]);
    let queue = &report["queues"][&a];
    assert_eq!(queue["active"], 3);
    assert_eq!(queue["queues"]["directed"]["active"], 3);
    assert_eq!(queue["queues"]["directed"]["waiting"], 20);
    assert!((queue["share"].as_f64().unwrap() - 1.0 / 3.0).abs() < 1e-8);
    for (projects, expected) in [
        (Mode::Full { project: a.clone() }, 1.0),
        (
            Mode::Weighted {
                shares: Map::from([(a.clone(), 3), (b.clone(), 1)]),
            },
            0.75,
        ),
    ] {
        let preview = rt.project_focus(Some(Preferences {
            projects,
            ..Default::default()
        }))?;
        assert_eq!(preview["queues"][&a]["share"], expected);
    }
    let mut urgent = choices.clone();
    urgent.insert(0, plan(&a, "urgent", Priority::Critical));
    assert_eq!(
        focus::Focus::default()
            .select("local", 100, &coverage, &urgent)
            .unwrap()
            .index,
        0
    );
    // Offers that have not started are eligible again immediately.
    let mut pending = hints;
    pending.iter_mut().for_each(|h| h.started = false);
    link.offers.update(Instant::now(), pending);
    rt.state.lock().links.insert("peer".into(), link);
    let refreshed = rt.project_focus(None)?;
    assert_eq!(refreshed["queues"][&a]["active"], 0);
    assert_eq!(refreshed["queues"][&a]["queues"]["directed"]["waiting"], 23);
    Ok(())
}

#[tokio::test]
async fn peer_reviews_count_once_and_leave_the_other_required_seat_open() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("local.sqlite"), Identity::generate())?;
    let p = db.create(project())?;
    let (mut link, ids) = join_peer(&db, dir.path(), &p)?;
    let author = persistence::profile(&db, &p, &local(&p, &["implement", "draft"]))?;
    db.append(
        &p,
        Action::Objective {
            id: "request".into(),
            title: "Document the station timetable.".into(),
            revision: 1,
            priority: Priority::Directed,
        },
    )?;
    let task = persistence::plan(&db, &p, "request", false)?;
    persistence::start_attempt(&db, &p, &task, &author, "draft")?;
    db.append(
        &p,
        Action::Submit {
            rebased_from: None,
            attempt: "draft".into(),
            artifact: db.put(&p, b"Fixture timetable")?,
            changes: Default::default(),
            coauthors: Default::default(),
            usage: Usage::default(),
        },
    )?;
    let candidate = db.view(&p)?.attempts["draft"].result.clone().unwrap();
    // A validator has no agent. The owner still needs to distinguish its
    // report from work on a different submission for the same task.
    let pending = db.view(&p)?;
    let validation = Operation::Validate {
        candidate: candidate.clone(),
    };
    let mut checking = started(&pending, &validation, &ids[0]);
    checking.agent = None;
    link.offers.update(Instant::now(), vec![checking]);
    let links = Map::from([("peer".into(), link.clone())]);
    let charter = db.charter(&p)?;
    let policy = charter.current();
    let peers = coordination::Peers::read(&links, &pending, policy);
    assert_eq!(
        json!(peers.activity(&pending, policy).reports),
        json!([{
            "node":pending.agents[&ids[0]].node,"agent":null,"label":"Validating",
            "objective":null,"task":task,"candidate":candidate
        }])
    );
    db.append(
        &p,
        Action::Validate {
            candidate: candidate.clone(),
            checks: vec![Finding {
                check: "scope".into(),
                passed: true,
                proof: digest("scope"),
                failure: None,
            }],
        },
    )?;
    let view = db.view(&p)?;
    assert!(peers.activity(&view, policy).reports.is_empty());
    let op = Operation::Review {
        candidate: candidate.clone(),
    };
    let rt = Runtime::new(db, dir.path().into(), None)?;
    rt.state
        .lock()
        .settings
        .projects
        .insert(p.clone(), Assignment::new(view.spec.clone()));
    let first = started(&view, &op, &ids[0]);
    let mut hints = vec![first.clone(), first];
    for (n, index, expected) in [(1, 0, 1), (2, 1, 0), (2, 2, 0)] {
        hints.push(started(&view, &op, &ids[index]));
        link.offers.update(Instant::now(), hints.clone());
        rt.state.lock().links.insert("peer".into(), link.clone());
        let snapshot = rt.dashboard(Some(&p))?;
        let reports = snapshot["peer_work"].as_array().unwrap();
        assert!(!reports.is_empty());
        for report in reports {
            assert_eq!(report["candidate"], candidate.as_str());
            assert_eq!(report["label"], "Reviewing");
        }
        let report = rt.project_focus(None)?;
        let queue = &report["queues"][&p]["queues"]["directed"];
        assert_eq!(queue["active"], n);
        assert_eq!(queue["waiting"], expected);
    }
    assert_eq!(
        rt.db
            .view(&p)?
            .candidates
            .values()
            .next()
            .unwrap()
            .reviews
            .len(),
        0
    );
    Ok(())
}
