use super::*;
use kithrail_scheduler::{
    WorkStep,
    focus::{Mode, Policy as Preferences},
};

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
        preview.observe(&view, &Preferences::default(), running, at, None);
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
    Ok(())
}
