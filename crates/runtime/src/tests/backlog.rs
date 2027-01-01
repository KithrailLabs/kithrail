use super::*;

mod cancellation;
mod parallel;
mod reconciliation;

fn submit(db: &Store, project: &str, id: &str, title: &str, priority: Priority) -> Result<()> {
    db.append(
        project,
        Action::Objective {
            id: id.into(),
            title: title.into(),
            priority,
            revision: 1,
        },
    )?;
    Ok(())
}

fn route_outline(count: usize) -> String {
    (1..=count)
        .map(|i| format!("Add a route to station {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn planning_falls_back_only_when_the_granted_turn_will_not_fit() -> Result<()> {
    use routing::Planning;
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("plans.db"), Identity::generate())?;
    let p = db.create(project())?;
    let mut binding = local(&p, &["classify", "plan"]);
    binding.context = 2048;
    let id = persistence::profile(&db, &p, &binding)?;
    let view = db.view(&p)?;
    let mut agent = view.agents[&id].clone();
    let title = "Design a new station timetable.";
    let limit = Settings::default().max_tokens;
    let route = |a: &Agent, t: &str| Planning::route(a, false, t, limit);
    assert_eq!(route(&agent, title), Planning::Classify);
    assert!(!route(&agent, title).preferred(false));
    assert!(Planning::fits(&prompts::classify(title), agent.context));
    assert_eq!(route(&agent, &"x".repeat(2048)), Planning::Rules);
    agent.capabilities.remove("classify");
    assert_eq!(route(&agent, title), Planning::Rules);
    agent.context = 3072;
    assert_eq!(route(&agent, title), Planning::Rules);
    agent.context = 8192;
    let full = route(&agent, title);
    assert_eq!(full, Planning::Model(3072));
    assert!(full.preferred(false));
    let mut prompt = prompts::plan(title, &json!({"objective":title}), limit);
    assert!(Planning::fits(&prompt, agent.context));
    prompt.prompt.push_str(&"x".repeat(5000));
    assert!(!Planning::fits(&prompt, agent.context));
    Ok(())
}

#[tokio::test]
async fn oversized_outline_keeps_the_request_and_recovers_at_the_plan_limit() -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let path = home.path().join("plans.db");
    let open = || Runtime::new(Store::open(&path, who.clone())?, home.path().into(), None);
    let rt = open()?;
    let spec = project();
    let p = rt.db.create(spec.clone())?;
    let title = route_outline(MAX_PLAN_TASKS + 1);
    submit(&rt.db, &p, "routes", &title, Priority::Directed)?;
    let outcome = rt.outcome(&p, Some("routes"), None)?;
    assert_eq!(outcome["status"], "needs_direction");
    assert!(outcome["problem"].as_str().unwrap().contains("128"));
    let recap = rt.recap(Some(&p), true, None, None)?;
    assert_eq!(recap["items"][0]["phase"], "revise_goal");
    assert_eq!(recap["items"][0]["attention"], true);
    drop(rt);

    let rt = open()?;
    rt.db.rebuild(&p)?;
    let view = rt.db.view(&p)?;
    assert_eq!(view.objectives["routes"].title, title);
    assert!(!goals::can_plan(&view, &view.objectives["routes"]));
    let dashboard = rt.dashboard(Some(&p))?;
    assert_eq!(
        dashboard["goal_status"]["routes"]["problem"],
        outcome["problem"]
    );
    let valid = route_outline(MAX_PLAN_TASKS);
    rt.control(Control::Steer {
        project: p.clone(),
        objective: "routes".into(),
        revision: 1,
        title: valid.clone(),
        goal: None,
    })
    .await?;
    let view = rt.db.view(&p)?;
    assert!(goals::can_plan(&view, &view.objectives["routes"]));
    assert!(rt.dashboard(Some(&p))?["goal_status"]["routes"].is_null());
    let tasks = prompts::rule_plan(&valid, &prompts::rules(&valid), &spec)?;
    assert_eq!(tasks.len(), MAX_PLAN_TASKS);
    rt.control(Control::Plan {
        project: p.clone(),
        objective: "routes".into(),
        revision: 2,
        tasks,
    })
    .await?;
    assert!(rt.db.view(&p)?.objectives["routes"].planned);
    Ok(())
}

#[tokio::test]
async fn measured_outline_reserves_the_final_criterion_on_each_revision() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("goals.db"), Identity::generate())?;
    let spec = kithrail_project::example()?.0;
    let p = db.create(spec.clone())?;
    let rt = Runtime::new(db, home.path().into(), None)?;
    let valid = format!(
        "Implement a route index\nAcceptance criteria:\n{}",
        route_outline(29)
    );
    let over = format!("{valid}\nInclude transfers");
    let tasks = prompts::rule_plan(&over, &prompts::rules(&over), &spec)?;
    assert_eq!(tasks[0].criteria.len(), Work::MAX_CRITERIA);
    assert!(prompts::outline_problem(&over, &spec, false).is_none());
    rt.db.append(
        &p,
        goals::objective(
            "route".into(),
            1,
            over,
            Priority::Directed,
            persistence::numeric(&spec).resolve(&spec)?,
        ),
    )?;
    let view = rt.db.view(&p)?;
    assert!(!goals::can_plan(&view, &view.objectives["route"]));
    assert!(
        goals::problem(&view, &view.objectives["route"])
            .unwrap()
            .contains("numeric target")
    );
    rt.control(Control::Steer {
        project: p.clone(),
        objective: "route".into(),
        revision: 1,
        title: valid,
        goal: None,
    })
    .await?;
    let view = rt.db.view(&p)?;
    assert!(goals::can_plan(&view, &view.objectives["route"]));
    let task = persistence::plan(&rt.db, &p, "route", false)?;
    let planned = rt.db.view(&p)?;
    assert_eq!(planned.tasks[&task].work.criteria.len(), Work::MAX_CRITERIA);
    assert!(planned.final_target(&planned.tasks[&task]).is_some());
    Ok(())
}

// Check the choice synchronously before the single-thread runtime yields to
// the worker. Let the picked job finish in a private VM before polling again.
async fn next_job(rt: &Arc<Runtime>, expected: &str, action: &str) -> Result<()> {
    rt.dispatch()?;
    {
        let state = rt.state.lock();
        assert_eq!(state.jobs.len(), 1, "one available slot");
        let job = state.jobs.values().next().unwrap();
        eprintln!("selected {:?} from {}", job.op, job.project);
        assert_eq!(job.label(), action);
        assert_eq!(job.project, expected);
    }
    tokio::time::timeout(Duration::from_secs(75), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn missing_local_weights_preserve_the_draft_and_defer_only_that_worker() -> Result<()> {
    use kithrail_inference::MissingWeights;
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("node.db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let p = db.create(project())?;
    let mut first = local(&p, &["implement"]);
    let Endpoint::Local { worker } = &mut first.endpoint else {
        unreachable!()
    };
    // Use the real cold-start adapter. Neither an absent nor a damaged file
    // may make it past verification to this non-executable fixture.
    worker.executable = home.path().join("worker");
    std::fs::write(&worker.executable, b"fixture")?;
    let weights = home.path().join("missing.gguf");
    worker.weights = weights.clone();
    worker.gpu = false;
    let alternate = kithrail_inference::catalog()?
        .into_iter()
        .find(|m| m.name != first.model && m.context >= first.context)
        .unwrap();
    let mut second = first.clone();
    second.id = "other".into();
    second.model = alternate.name;
    second.family = alternate.family;
    if let Endpoint::Local { worker } = &mut second.endpoint {
        worker.model.clone_from(&second.model);
        worker.weights = home.path().join("other.gguf");
    }
    rt.configure(Settings {
        contribution: enabled(),
        projects: Map::from([(p.clone(), Assignment::new(project()).with_validation())]),
        bindings: [first, second]
            .into_iter()
            .map(|b| (b.id.clone(), b))
            .collect(),
        ..Default::default()
    })?;
    rt.state.lock().health = volunteers::reading(600);
    let bindings = rt.settings().bindings;
    let author = persistence::profile(&db, &p, &bindings["local"])?;
    persistence::profile(&db, &p, &bindings["other"])?;
    submit(
        &db,
        &p,
        "route",
        "Describe the passenger route",
        Priority::Directed,
    )?;
    let task = persistence::plan(&db, &p, "route", false)?;
    let v = db.view(&p)?;
    let prompt = prompts::draft(&json!({"task":v.tasks[&task].work}), 256, true);
    let job = |attempt: &str| Job {
        key: format!("{p}/work/{task}"),
        project: p.clone(),
        task: Some(task.clone()),
        agent: Some(author.clone()),
        start: now(),
        spec: digest(&v.spec),
        epoch: v.epoch,
        op: Operation::Implement {
            attempt: attempt.into(),
            score: 100_000,
        },
        provider: Some(rt.state.lock().adapters["local"].clone()),
        token: CancellationToken::new(),
    };
    let first = job("interrupted");
    persistence::start_attempt(&db, &p, &task, &author, "interrupted")?;
    let saved = db.put(&p, b"An earlier draft.")?;
    db.append(
        &p,
        Action::Checkpoint {
            attempt: "interrupted".into(),
            summary: "Keep the destination.".into(),
            artifact: Some(saved.clone()),
            continued_from: None,
            suspend: false,
        },
    )?;
    let before = now();
    let error = rt.generate(&first, &prompt, true).await.unwrap_err();
    assert!(error.is::<MissingWeights>(), "{error:?}");
    assert!(first.token.is_cancelled());
    rt.interrupted(&first, "interrupted", &error, first.token.is_cancelled());
    let after = db.view(&p)?;
    let paused = &after.attempts["interrupted"];
    assert!(paused.suspended && paused.failure.is_none());
    assert_eq!(paused.artifact.as_ref(), Some(&saved));
    assert_eq!(after.attempts_used(&after.tasks[&task]), 0);
    let usage = db.generation_stats(&p)?;
    assert_eq!(usage.len(), 1);
    assert_eq!((usage[0].interruptions, usage[0].failures), (1, 0));
    assert_eq!((usage[0].input, usage[0].output), (0, 0));
    assert!(db.allowances()?.is_empty());
    let delays = rt.state.lock().retry.clone();
    assert_eq!(delays.len(), 1);
    assert!((before + 90..=now() + 90).contains(&delays["provider/local"]));
    let status = rt.dashboard(Some(&p))?;
    let coverage = &status["projects"][0]["coverage"];
    assert_eq!(coverage["delayed"], 1);
    assert_eq!(coverage["directed"]["authors"], 1);
    assert_eq!(coverage["validation"], true);

    // Expire the delay without sleeping. A replacement still has to pass
    // the original size and integrity checks before generation.
    rt.state.lock().retry.insert("provider/local".into(), 0);
    rt.dispatch()?;
    assert!(rt.state.lock().retry.is_empty());
    let status = rt.dashboard(Some(&p))?;
    assert_eq!(status["projects"][0]["coverage"]["directed"]["authors"], 2);
    std::fs::write(&weights, b"not a model")?;
    let retry = job("verify");
    persistence::start_attempt(&db, &p, &task, &author, "verify")?;
    let error = rt.generate(&retry, &prompt, true).await.unwrap_err();
    assert!(!error.is::<MissingWeights>() && !retry.token.is_cancelled());
    assert_eq!(error.to_string(), "wrong weight size or invalid file");
    assert!(rt.state.lock().retry.is_empty());
    rt.interrupted(&retry, "verify", &error, retry.token.is_cancelled());
    let after = db.view(&p)?;
    assert_eq!(after.attempts_used(&after.tasks[&task]), 1);
    Ok(())
}

#[tokio::test]
async fn read_only_plans_wait_without_an_attempt_until_edits_are_approved() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().join("checkout");
    std::fs::create_dir(&root)?;
    let rt = Runtime::new(
        Store::open(home.path().join("node.db"), Identity::generate())?,
        home.path().into(),
        None,
    )?;
    let writable = kithrail_project::example()?.0;
    let mut spec = writable.clone();
    spec.repos[0].writable.clear();
    let p = rt.db.create(spec.clone())?;
    let mut assignment = Assignment::new(spec.clone());
    assignment.roots.insert("demo".into(), root);
    rt.configure(Settings {
        contribution: enabled(),
        projects: Map::from([(p.clone(), assignment)]),
        bindings: Map::from([("local".into(), local(&p, &["plan", "implement"]))]),
        ..Default::default()
    })?;
    rt.state.lock().health = volunteers::reading(900);
    let binding = rt.settings().bindings["local"].clone();
    let agent = persistence::profile(&rt.db, &p, &binding)?;
    submit(
        &rt.db,
        &p,
        "route",
        "Check the boarding station",
        Priority::Directed,
    )?;
    let view = rt.db.view(&p)?;
    let mut job = Job {
        key: workflow::plan_key(&p, "route", 1),
        project: p.clone(),
        task: None,
        agent: Some(agent),
        start: now(),
        spec: digest(&view.spec),
        epoch: view.epoch,
        op: Operation::Plan {
            objective: "route".into(),
            revision: 1,
        },
        provider: Some(Arc::new(Scripted {
            binding,
            name: "Fixture Worker".into(),
        })),
        token: CancellationToken::new(),
    };
    rt.permitted(&job, &view)?;
    let waiting = || -> Result<u64> {
        Ok(
            rt.project_focus(None)?["queues"][&p]["queues"]["directed"]["waiting"]
                .as_u64()
                .unwrap_or_default(),
        )
    };
    assert_eq!(waiting()?, 1);
    let task = persistence::plan(&rt.db, &p, "route", false)?;
    job.key = format!("{p}/work/{task}");
    job.task = Some(task.clone());
    job.op = Operation::Implement {
        attempt: "readonly".into(),
        score: 100_000,
    };
    assert_eq!(
        rt.perform(&job).await.unwrap_err().to_string(),
        workflow::READ_ONLY_CHECKOUT
    );
    let dashboard = rt.dashboard(Some(&p))?;
    assert_eq!(dashboard["waiting"][&task][0], workflow::READ_ONLY_CHECKOUT);
    assert!(dashboard["bids"].as_array().unwrap().is_empty());
    assert!(rt.db.view(&p)?.attempts.is_empty());
    assert_eq!(waiting()?, 0);

    rt.db.append(
        &p,
        Action::Project {
            previous: Some(digest(&spec)),
            spec: Box::new(writable.clone()),
        },
    )?;
    let updated = rt.db.view(&p)?;
    assert!(rt.permitted(&job, &updated).is_err());
    job.spec = digest(&updated.spec);
    assert!(rt.permitted(&job, &updated).is_err());
    let mut settings = rt.settings();
    settings.projects.get_mut(&p).unwrap().spec = writable;
    rt.configure(settings)?;
    rt.state.lock().health = volunteers::reading(900);
    rt.permitted(&job, &updated)?;
    assert_eq!(waiting()?, 1);
    assert_eq!(updated.state(&updated.tasks[&task], now()), State::Ready);
    Ok(())
}

#[tokio::test]
async fn checkout_lost_after_admission_preserves_the_last_attempt_across_restart() -> Result<()> {
    use workflow::setup::Hold;
    let home = tempfile::tempdir()?;
    let root = home.path().join("checkout");
    let absent = home.path().join("unmounted");
    std::fs::create_dir(&root)?;
    let who = Identity::generate();
    let open = || {
        Runtime::new(
            Store::open(home.path().join("node.db"), who.clone())?,
            home.path().into(),
            None,
        )
    };
    let rt = open()?;
    let spec = kithrail_project::example()?.0;
    let p = rt.db.create(spec.clone())?;
    let other = rt.db.create(project())?;
    let mut assignment = Assignment::new(spec);
    assignment.roots.insert("demo".into(), root.clone());
    rt.configure(Settings {
        contribution: enabled(),
        projects: Map::from([
            (p.clone(), assignment),
            (other.clone(), Assignment::new(project())),
        ]),
        bindings: Map::from([("local".into(), local(&p, &["implement"]))]),
        ..Default::default()
    })?;
    rt.state.lock().health = volunteers::reading(600);
    let binding = rt.settings().bindings["local"].clone();
    let agent = persistence::profile(&rt.db, &p, &binding)?;
    submit(
        &rt.db,
        &p,
        "route",
        "Check the boarding station",
        Priority::Critical,
    )?;
    submit(
        &rt.db,
        &other,
        "note",
        "Explain the route",
        Priority::Directed,
    )?;
    let task = persistence::plan(&rt.db, &p, "route", false)?;
    let view = rt.db.view(&p)?;
    let mut job = Job {
        key: format!("{p}/work/{task}"),
        project: p.clone(),
        task: Some(task.clone()),
        agent: Some(agent.clone()),
        start: now(),
        spec: digest(&view.spec),
        epoch: view.epoch,
        op: Operation::Implement {
            attempt: "offline".into(),
            score: 100_000,
        },
        provider: Some(Arc::new(Scripted {
            binding,
            name: "Fixture Worker".into(),
        })),
        token: CancellationToken::new(),
    };
    for attempt in ["first", "second"] {
        persistence::start_attempt(&rt.db, &p, &task, &agent, attempt)?;
        rt.interrupted(&job, attempt, &anyhow::anyhow!("invalid edit"), false);
    }
    // Simulate removal between selection and the first Git read. No VM or
    // model should be reached and no host path belongs in shared history.
    std::fs::rename(&root, &absent)?;
    let error = rt.perform(&job).await.unwrap_err();
    assert_eq!(
        error.downcast_ref::<Hold>(),
        Some(&Hold::Checkout),
        "{error:?}"
    );
    rt.interrupted(&job, "offline", &error, false);
    drop(rt);

    let rt = open()?;
    let view = rt.db.view(&p)?;
    assert!(view.attempts["offline"].suspended);
    assert_eq!(
        view.attempts["offline"].checkpoint.as_deref(),
        Some(Hold::Checkout.message())
    );
    assert_eq!(view.attempts_used(&view.tasks[&task]), ROUND_LIMIT - 1);
    let report = rt.project_focus(None)?;
    assert_eq!(report["skipped"][&p], Hold::Checkout.message());
    assert_eq!(report["queues"][&other]["share"], 1.0);
    let dashboard = rt.dashboard(Some(&p))?;
    assert_eq!(dashboard["project_focus"]["skipped"], report["skipped"]);
    assert_eq!(dashboard["waiting"][&task][0], Hold::Checkout.message());
    assert!(dashboard["bids"].as_array().unwrap().is_empty());

    // An existing but malformed checkout is a real error. Only a confirmed
    // absence allows a deferral. A restored valid repo runs in the VM trial.
    std::fs::rename(&absent, &root)?;
    assert!(rt.project_focus(None)?["skipped"][&p].is_null());
    rt.state.lock().health = volunteers::reading(600);
    job.op = Operation::Implement {
        attempt: "malformed".into(),
        score: 100_000,
    };
    let error = rt.perform(&job).await.unwrap_err();
    assert!(!error.is::<Hold>());
    rt.interrupted(&job, "malformed", &error, false);
    let view = rt.db.view(&p)?;
    assert_eq!(view.attempts_used(&view.tasks[&task]), ROUND_LIMIT);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a private VM, scripted providers and temporary encrypted profiles"]
async fn urgent_implementation_survives_a_backlog_across_projects() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("projects.db"), Identity::generate())?;
    let ideas = db.create(ProjectSpec::observe(
        "Station ideas",
        "Describe new train stations.",
    ))?;
    let incident = db.create(ProjectSpec::observe(
        "Timetable",
        "A railway across a small valley",
    ))?;
    let paused = db.create(ProjectSpec::observe("Tickets", "Describe ticket prices."))?;
    let (checkout, source) = route_checkout(home.path())?;
    let routes = db.create(source)?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let scratch = home.path().join("guests");
    std::fs::create_dir(&scratch)?;
    let skills = ["plan", "implement"];
    start(&rt, &incident, environment(&scratch)?, &skills)?;
    let mut settings = rt.settings();
    settings.contribution.slots = 1;
    let mut binding = local(&incident, &skills);
    for p in [&paused, &ideas, &routes] {
        binding.projects.insert(p.to_owned());
        settings.projects.insert(
            p.to_owned(),
            Assignment::new(db.view(p)?.spec).with_validation(),
        );
    }
    settings
        .projects
        .get_mut(&routes)
        .unwrap()
        .roots
        .insert("demo".into(), checkout.clone());
    settings
        .bindings
        .insert(binding.id.clone(), binding.clone());
    rt.configure(settings)?;
    let agent = prompts::agent(
        &binding,
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    for p in [&paused, &ideas, &incident, &routes] {
        db.append(
            p,
            Action::Profile {
                agent: agent.clone(),
            },
        )?;
    }
    rt.state.lock().adapters.insert(
        binding.id.clone(),
        Arc::new(Scripted {
            binding,
            name: agent.profile.name.clone(),
        }),
    );

    submit(
        &db,
        &paused,
        "price",
        "Repair the fare formula",
        Priority::Critical,
    )?;
    db.append(&paused, Action::Pause { paused: true })?;
    for i in 0..7 {
        submit(
            &db,
            &ideas,
            &format!("stop-{i}"),
            &format!("Propose a route to station {i}"),
            Priority::Evolution,
        )?;
    }
    submit(
        &db,
        &ideas,
        "directions",
        "Explain the outbound route and station locations",
        Priority::Directed,
    )?;
    submit(
        &db,
        &incident,
        "incident",
        "Specify route rules",
        Priority::Critical,
    )?;
    db.append(
        &incident,
        Action::Plan {
            objective: "incident".into(),
            revision: 1,
            tasks: vec![Work {
                key: "route".into(),
                title: "Specify route rules".into(),
                domain: "design".into(),
                criteria: vec!["Describe a named station and a directed route.".into()],
                depends: vec![],
                risk: Risk::Routine,
                needs: Needs::default(),
            }],
        },
    )?;

    next_job(&rt, &incident, "Implementing").await?;
    next_job(&rt, &incident, "Validating").await?;
    let pending = db.view(&incident)?;
    let task = &pending.tasks[&task_id("incident", 1, "route")];
    assert_eq!(pending.state(task, now()), State::Review);

    // Our only local agent wrote the proposal. Full focus must leave
    // the slot empty until an eligible reviewer appears or scope changes.
    let initial = rt.state.lock().focus.policy.clone();
    let mut focused = initial.clone();
    focused.projects = kithrail_scheduler::focus::Mode::Full {
        project: incident.clone(),
    };
    rt.set_focus(initial.revision(), focused.clone())?;
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    assert!(db.view(&ideas)?.objectives.values().all(|o| !o.planned));

    // Return to dynamic allocation. The missing independent reviewer
    // and an offline checkout cannot strand another project's requests.
    rt.set_focus(focused.revision(), initial)?;
    submit(
        &db,
        &routes,
        "routes",
        "Open the east route at six",
        Priority::Critical,
    )?;
    db.append(
        &routes,
        Action::Plan {
            objective: "routes".into(),
            revision: 1,
            tasks: vec![Work {
                key: "east".into(),
                domain: "code".into(),
                title: "Open the east route earlier".into(),
                criteria: vec!["The east train opens at six".into()],
                depends: vec![],
                risk: Risk::Routine,
                needs: Needs::default(),
            }],
        },
    )?;
    let offline = home.path().join("unmounted");
    std::fs::rename(&checkout, &offline)?;
    next_job(&rt, &ideas, "Planning").await?;
    let report = rt.project_focus(None)?;
    assert_eq!(report["last"]["project"], ideas);
    assert_eq!(report["last"]["kind"], "directed");
    let view = db.view(&ideas)?;
    assert!(view.objectives["directions"].planned);
    assert_eq!(view.objectives.values().filter(|o| !o.planned).count(), 7);
    assert!(!db.view(&paused)?.objectives["price"].planned);
    assert!(db.view(&routes)?.attempts.is_empty());
    assert_eq!(
        report["skipped"][&routes],
        workflow::setup::Hold::Checkout.message()
    );
    std::fs::rename(&offline, &checkout)?;
    next_job(&rt, &routes, "Implementing").await?;
    let resumed = db.view(&routes)?;
    assert_eq!(resumed.candidates.len(), 1);
    assert_eq!(resumed.attempts.len(), 1);
    assert_eq!(
        std::fs::read_to_string(checkout.join("src/east.sh"))?,
        "echo eight\n"
    );
    assert!(
        db.view(&incident)?
            .candidates
            .values()
            .all(|c| c.reviews.is_empty())
    );
    hosted_planning().await?;
    interrupted_implementation().await
}

struct DraftProbe {
    binding: Binding,
    prompts: Mutex<Vec<Prompt>>,
    valid_second: bool,
    interrupted: bool,
}

#[async_trait]
impl Provider for DraftProbe {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(
        &self,
        p: &Prompt,
        _: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        let mut calls = self.prompts.lock();
        calls.push(p.clone());
        if self.interrupted {
            bail!("worker stopped");
        }
        if calls.len() == 2 && self.valid_second {
            return Ok(Completion {
                text: json!({"document":"The library will remain closed during the storm."})
                    .to_string(),
                input: 67,
                output: 14,
                millis: 120,
                peak_mib: 128,
            });
        }
        stream(Update::Text {
            delta: "partial draft marker".into(),
        });
        stream(Update::Usage {
            input: 53,
            output: 32,
        });
        Err(kithrail_providers::InvalidOutput.into())
    }
}

#[tokio::test]
#[ignore = "requires a private VM and scripted local provider"]
async fn incomplete_draft_has_one_bounded_correction() -> Result<()> {
    for (limit, valid_second, interrupted, expected_calls) in [
        (2, true, false, 2),
        (1, true, false, 1),
        (6, false, false, 2),
        (6, false, true, 1),
    ] {
        let home = tempfile::tempdir()?;
        let db = Store::open(home.path().join("draft.db"), Identity::generate())?;
        let spec = ProjectSpec::observe("Library", "Inform library patrons of closures.");
        let project = db.create(spec.clone())?;
        let rt = Runtime::new(db.clone(), home.path().into(), None)?;
        let skills = ["draft"];
        start(&rt, &project, environment(home.path())?, &skills)?;
        let mut settings = rt.settings();
        settings.max_generations = limit;
        rt.configure(settings)?;
        let binding = local(&project, &skills);
        let agent = prompts::agent(
            &rt.settings().projects[&project].scoped(&binding),
            &db.identity().id(),
            Profile {
                personality: None,
                name: "Fixture Worker".into(),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
        )?;
        db.append(&project, Action::Profile { agent })?;
        let probe = Arc::new(DraftProbe {
            binding,
            prompts: Mutex::default(),
            valid_second,
            interrupted,
        });
        rt.state
            .lock()
            .adapters
            .insert("local".into(), probe.clone());
        let title = "Write a short notice that the library is closed during the storm.";
        submit(&db, &project, "closure", title, Priority::Directed)?;
        db.append(
            &project,
            Action::Plan {
                objective: "closure".into(),
                revision: 1,
                tasks: prompts::rule_plan(title, &prompts::rules(title), &spec)?,
            },
        )?;
        next_job(&rt, &project, "Implementing").await?;
        let calls = probe.prompts.lock();
        assert_eq!(calls.len(), expected_calls);
        if expected_calls == 2 {
            assert_ne!(calls[0].prompt, calls[1].prompt);
            assert!(calls[1].prompt.contains(title));
            assert!(!calls[1].prompt.contains("partial draft marker"));
            assert!(calls[1].max_tokens <= calls[0].max_tokens);
        }
        let view = db.view(&project)?;
        assert_eq!(view.attempts.len(), 1);
        let a = view.attempts.values().next().unwrap();
        let records = db.generation_stats(&project)?;
        assert_eq!(records.len(), 1);
        let stats = &records[0];
        assert_eq!(stats.calls, expected_calls as u64);
        assert_eq!(stats.failures, stats.calls - u64::from(a.result.is_some()));
        assert_eq!((a.usage.input, a.usage.output), (stats.input, stats.output));
        if expected_calls == 2 && valid_second {
            assert_eq!(
                (a.usage.input, a.usage.output, a.usage.peak_mib),
                (120, 46, 128)
            );
            assert!(a.failure.is_none());
            let candidate = &view.candidates[a.result.as_ref().unwrap()];
            assert!(
                !candidate.published && candidate.checks.is_empty() && candidate.reviews.is_empty()
            );
        } else {
            assert!(a.failure.is_some() && view.candidates.is_empty());
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum PlanReply {
    NoRoom,
    Malformed,
    Cancelled,
    Timeout,
}

struct Planner(Binding, PlanReply);

#[async_trait]
impl Provider for Planner {
    fn binding(&self) -> &Binding {
        &self.0
    }

    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        if self.0.payment == Payment::Free {
            ensure!(
                prompt.schema.as_ref().unwrap()["properties"]
                    .get("domain")
                    .is_some()
            );
            return Ok(Completion {
                text: json!({"domain":"code","difficulty":2,"risk":"routine","seconds":180})
                    .to_string(),
                input: 16,
                output: 12,
                millis: 2,
                peak_mib: 0,
            });
        }
        ensure!(
            prompt.schema.as_ref().unwrap()["properties"]
                .get("tasks")
                .is_some()
        );
        stream(Update::Dispatched);
        if self.1 == PlanReply::Timeout {
            bail!("provider timed out");
        }
        stream(Update::Usage {
            input: 25,
            output: 7,
        });
        if self.1 == PlanReply::Cancelled {
            // Cancellation wins even if the response parser just rejected the reply.
            token.cancel();
        }
        Err(kithrail_providers::InvalidOutput.into())
    }
}

async fn hosted_planning() -> Result<()> {
    for (reply, restart) in [
        (PlanReply::NoRoom, false),
        (PlanReply::Malformed, false),
        (PlanReply::Cancelled, false),
        (PlanReply::Timeout, false),
        (PlanReply::Timeout, true),
    ] {
        let title = if matches!(reply, PlanReply::NoRoom | PlanReply::Timeout) {
            "Implement a searchable index of passenger routes"
        } else {
            "Implement the route index\nThen write an integration test"
        };
        let home = tempfile::tempdir()?;
        let path = home.path().join("plans.db");
        let who = Identity::generate();
        let open = || Runtime::new(Store::open(&path, who.clone())?, home.path().into(), None);
        let rt = open()?;
        let mut spec = project();
        spec.allowed_providers.insert("codex".into());
        // The restart case also queues a local-only checkout. Both display
        // names and objective IDs collide, but their authority never does.
        let checkout = restart.then(|| route_checkout(home.path())).transpose()?;
        if let Some((_, other)) = &checkout {
            spec.name.clone_from(&other.name);
        }
        let p = rt.db.create(spec.clone())?;
        let assignment = Assignment::new(spec.clone());
        let mut binding = coverage::included(&p, "planner", &["plan"]);
        if reply == PlanReply::NoRoom {
            binding.context = 2048;
        }
        let account = binding.payment.account().unwrap();
        coverage::register(&rt.db, &p, &assignment, &binding)?;
        let mut bindings = Map::from([(binding.id.clone(), binding.clone())]);
        let mut projects = Map::from([(p.clone(), assignment.clone())]);
        if reply == PlanReply::Cancelled {
            let other = rt.db.create(spec.clone())?;
            let shared = bindings.get_mut(&binding.id).unwrap();
            shared.projects.insert(other.clone());
            coverage::register(&rt.db, &other, &assignment, shared)?;
            projects.insert(other, assignment.clone());
        }
        if reply == PlanReply::Malformed {
            // Prefer the planner that fits, even on a shared billing account.
            let mut small = coverage::sibling(&binding, "small");
            small.context = 2048;
            coverage::register(&rt.db, &p, &assignment, &small)?;
            bindings.insert(small.id.clone(), small);
        }
        if reply == PlanReply::Timeout {
            // Another model shares this account. Only the independent
            // classifier can proceed while the planner's charge is pending.
            for other in [
                coverage::sibling(&binding, "another"),
                local(&p, &["classify"]),
            ] {
                coverage::register(&rt.db, &p, &assignment, &other)?;
                bindings.insert(other.id.clone(), other);
            }
        }
        rt.db.configure_allowance(
            account,
            kithrail_store::Allowance {
                capacity: 8,
                ..Default::default()
            },
        )?;
        let mut settings = Settings {
            vm: Some(environment(home.path())?),
            contribution: enabled(),
            projects: projects.clone(),
            bindings: bindings.clone(),
            ..Default::default()
        };
        let concurrent = if let Some((root, spec)) = checkout {
            Some(parallel::Queue::prepare(&rt, &mut settings, root, spec).await?)
        } else {
            None
        };
        rt.configure(settings)?;
        let install = |rt: &Runtime| {
            let mut state = rt.state.lock();
            state.health = volunteers::reading(600);
            for (id, worker) in &bindings {
                state
                    .adapters
                    .insert(id.clone(), Arc::new(Planner(worker.clone(), reply)));
            }
            if let Some(second) = &concurrent {
                second.install(&mut state.adapters);
            }
        };
        install(&rt);
        if reply == PlanReply::Malformed {
            // This critical request would win over the independent directed
            // request below if the scheduler offered it to the planner.
            let title = route_outline(MAX_PLAN_TASKS + 1);
            submit(&rt.db, &p, "large", &title, Priority::Critical)?;
            let before = rt.db.allowance(account)?;
            rt.dispatch()?;
            assert!(rt.state.lock().jobs.is_empty());
            // Even a pending job from an older scheduler must be refused
            // again at the generation boundary, before its reservation.
            let request = Job {
                key: format!("{p}/plan/large/1"),
                project: p.clone(),
                task: None,
                agent: Some(workflow::identity(&who.id(), &binding)),
                epoch: rt.db.view(&p)?.epoch,
                spec: digest(&spec),
                start: now(),
                op: Operation::Plan {
                    objective: "large".into(),
                    revision: 1,
                },
                provider: Some(Arc::new(Planner(binding.clone(), reply))),
                token: CancellationToken::new(),
            };
            let prompt = prompts::plan(&title, &json!({}), 256);
            let error = rt.generate(&request, &prompt, true).await.err().unwrap();
            assert!(error.to_string().contains("128 tasks"));
            assert_eq!(rt.db.account_usage(account)?.tokens.calls, 0);
            assert_eq!(rt.db.allowance(account)?, before);
        }
        submit(&rt.db, &p, "route", title, Priority::Directed)?;
        let before = rt.db.allowance(account)?;
        next_job(&rt, &p, "Planning").await?;
        let ledger = rt.db.allowance(account)?;
        let tokens = rt.db.account_usage(account)?.tokens;
        if reply == PlanReply::NoRoom {
            let view = rt.db.view(&p)?;
            assert!(view.objectives["route"].planned);
            assert_eq!(view.tasks[&task_id("route", 1, "work1")].work.title, title);
            assert_eq!(tokens.calls, 0);
            assert_eq!(ledger, before);
            assert!(
                !rt.state
                    .lock()
                    .retry
                    .contains_key(&format!("{p}/plan/route/1"))
            );
            rt.dispatch()?;
            assert!(rt.state.lock().jobs.is_empty());
            continue;
        }
        assert_eq!(tokens.calls, 1);
        assert_eq!((ledger.spent, ledger.billed_micros), (0, 0));
        assert_eq!(ledger.outstanding.len(), 1);
        let hold = ledger.outstanding.values().next().unwrap();
        assert_eq!((hold.units, hold.micros), (1, 0));
        let view = rt.db.view(&p)?;
        if reply != PlanReply::Malformed {
            assert!(view.needs_plan(&view.objectives["route"]));
            assert!(view.tasks.is_empty());
            let holds = |rt: &Runtime, p: &str| -> Result<Value> {
                Ok(rt.dashboard(Some(p))?["subscription_holds"]["planning"].clone())
            };
            if reply == PlanReply::Cancelled {
                let other = projects.keys().find(|id| *id != &p).unwrap();
                submit(&rt.db, other, "route", title, Priority::Directed)?;
                assert!(holds(&rt, &p)?["route"].is_object());
                assert_eq!(holds(&rt, other)?, json!({}));
                rt.control(Control::Steer {
                    project: p.clone(),
                    objective: "route".into(),
                    revision: 1,
                    title: "Implement the updated route index".into(),
                    goal: None,
                })
                .await?;
                assert_eq!(holds(&rt, &p)?, json!({}));
                assert_eq!(rt.db.allowance(account)?, ledger);
            }
            if reply == PlanReply::Timeout {
                assert!(!routing::simple(&view, &view.objectives["route"]));
                let fallback = if restart {
                    drop(rt);
                    open()?
                } else {
                    rt
                };
                install(&fallback);
                assert!(exposure(&fallback.db, &binding, true).is_ok());
                // All registered hosted planners share the held account.
                // No outcome report may disclose its alias or reservation ID.
                let classifier = fallback.state.lock().adapters.remove("local").unwrap();
                fallback.dispatch()?;
                assert!(fallback.state.lock().jobs.is_empty());
                let (id, _) = ledger.outstanding.first_key_value().unwrap();
                let blocked = &holds(&fallback, &p)?["route"];
                assert_eq!(blocked["reservations"], json!({"shared":id}));
                let report = fallback.outcome(&p, Some("route"), None)?;
                let message = report["planning_hold"].as_str().unwrap();
                assert!(message.contains("Account history"));
                assert_eq!(report["planning_hold"], blocked["reason"]);
                assert!(!report.to_string().contains(id.as_str()));
                assert!(!message.contains(account));
                assert_eq!(fallback.db.allowance(account)?, ledger);
                if let Some(second) = &concurrent {
                    second.finish(&fallback, &p).await?;
                    assert_eq!(holds(&fallback, &p)?["route"], *blocked);
                    assert_eq!(fallback.db.allowance(account)?, ledger);
                    assert_eq!(fallback.db.account_usage(account)?.tokens.calls, 1);
                }
                fallback
                    .state
                    .lock()
                    .adapters
                    .insert("local".into(), classifier);
                assert_eq!(holds(&fallback, &p)?, json!({}));
                assert!(fallback.outcome(&p, Some("route"), None)?["planning_hold"].is_null());
                next_job(&fallback, &p, "Planning").await?;
                assert_eq!(fallback.db.allowance(account)?, ledger);
                assert_eq!(fallback.db.account_usage(account)?.tokens.calls, 1);
                let planned = fallback.db.view(&p)?;
                assert_eq!(planned.tasks.len(), 1);
                assert!(!planned.needs_plan(&planned.objectives["route"]));
                assert_eq!(
                    planned.tasks[&task_id("route", 1, "work1")].work.title,
                    title
                );
            }
            continue;
        }
        assert_eq!((tokens.input, tokens.output), (25, 7));
        let expected = prompts::rule_plan(title, &prompts::rules(title), &spec)?;
        assert_eq!(expected.len(), 2);
        assert_eq!(view.tasks.len(), expected.len());
        assert_eq!(expected[1].depends, [expected[0].key.clone()]);
        for mut work in expected {
            // Signed plans use local keys. The projection qualifies each
            // dependency by its objective and revision before storage.
            for key in &mut work.depends {
                *key = task_id("route", 1, key);
            }
            assert_eq!(view.tasks[&task_id("route", 1, &work.key)].work, work);
        }
        drop(rt);

        // Restart removes the in-memory backoff. Capacity is still available,
        // so only the durable plan prevents another call to this planner.
        let resumed = open()?;
        install(&resumed);
        resumed.db.rebuild(&p)?;
        assert_eq!(digest(&view), digest(&resumed.db.view(&p)?));
        assert!(exposure(&resumed.db, &binding, true).is_ok());
        resumed.dispatch()?;
        assert!(resumed.state.lock().jobs.is_empty());
        assert_eq!(resumed.db.account_usage(account)?.tokens.calls, 1);
        assert_eq!(resumed.db.allowance(account)?, ledger);
        assert!(!view.objectives["large"].planned);
        resumed
            .control(Control::Steer {
                project: p.clone(),
                objective: "large".into(),
                revision: 1,
                title: "Add a route to station 1".into(),
                goal: None,
            })
            .await?;
        next_job(&resumed, &p, "Planning").await?;
        assert!(resumed.db.view(&p)?.objectives["large"].planned);
        assert_eq!(resumed.db.account_usage(account)?.tokens.calls, 2);
    }
    Ok(())
}

fn author_fixture(rt: &Runtime, vm: Option<Config>) -> Result<(Id, Id, [Binding; 3])> {
    let mut spec = project();
    spec.allowed_providers
        .extend(["codex", "cursor"].map(String::from));
    let p = rt.db.create(spec.clone())?;
    let assignment = Assignment::new(spec);
    let first = coverage::included(&p, "writer", &["implement"]);
    let sibling = coverage::sibling(&first, "second");
    let mut other = coverage::included(&p, "composer-2.5", &["implement"]);
    other.endpoint = Endpoint::Cursor {
        node: rt.home.join("unused-node"),
        adapter: rt.home.join("unused-adapter"),
    };
    other.payment = Payment::Included {
        account: "separate".into(),
        overages_disabled: true,
        expires: now() + 3600,
    };
    let mut bindings = Map::new();
    for b in [&first, &sibling, &other] {
        coverage::register(&rt.db, &p, &assignment, b)?;
        bindings.insert(b.id.clone(), b.clone());
    }
    for account in ["shared", "separate"] {
        rt.db.configure_allowance(
            account,
            kithrail_store::Allowance {
                capacity: 12,
                ..Default::default()
            },
        )?;
    }
    rt.configure(Settings {
        vm,
        contribution: enabled(),
        projects: Map::from([(p.clone(), assignment)]),
        bindings,
        ..Default::default()
    })?;
    rt.state.lock().adapters.clear();
    rt.state.lock().health = volunteers::reading(600);
    submit(
        &rt.db,
        &p,
        "route",
        "Describe the passenger route",
        Priority::Directed,
    )?;
    let task = persistence::plan(&rt.db, &p, "route", false)?;
    Ok((p, task, [first, sibling, other]))
}

#[tokio::test]
async fn closing_contribution_hours_preserves_the_last_attempt_after_restart() -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let path = home.path().join("data");
    let open = || Runtime::new(Store::open(&path, who.clone())?, home.path().into(), None);
    let rt = open()?;
    let (p, task, [first, _, other]) = author_fixture(&rt, None)?;
    let v = rt.db.view(&p)?;
    let job = |binding: &Binding, attempt: &str| Job {
        key: format!("{p}/work/{task}"),
        project: p.clone(),
        task: Some(task.clone()),
        agent: Some(workflow::identity(&who.id(), binding)),
        start: now(),
        spec: digest(&v.spec),
        epoch: v.epoch,
        op: Operation::Implement {
            attempt: attempt.into(),
            score: 100_000,
        },
        provider: Some(Arc::new(Scripted {
            binding: binding.clone(),
            name: "Fixture Worker".into(),
        })),
        token: CancellationToken::new(),
    };
    for attempt in ["invalid-one", "invalid-two"] {
        let failed = job(&first, attempt);
        persistence::start_attempt(&rt.db, &p, &task, failed.worker()?, attempt)?;
        rt.interrupted(&failed, attempt, &anyhow::anyhow!("invalid edit"), false);
    }
    let last = job(&first, "last");
    persistence::start_attempt(&rt.db, &p, &task, last.worker()?, "last")?;
    let saved = "Preparing the route description.";
    rt.db.append(
        &p,
        Action::Checkpoint {
            attempt: "last".into(),
            summary: saved.into(),
            artifact: None,
            continued_from: None,
            suspend: false,
        },
    )?;
    let prompt = prompts::draft(&json!({"task":v.tasks[&task].work}), 256, false);
    let error = rt
        .generate_checked(&last, &prompt, CallPlan::single(true), &[], None, |_| {
            // Simulate the hour boundary after a reply but before its use.
            // Exclude every hour so clock rollover cannot affect the test.
            rt.state.lock().settings.contribution.utc_hours.clear();
            Ok(())
        })
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Outside contribution hours");
    assert!(last.token.is_cancelled());
    rt.interrupted(&last, "last", &error, last.token.is_cancelled());
    drop(rt);

    let rt = open()?;
    rt.state.lock().health = volunteers::reading(600);
    let restored = rt.db.view(&p)?;
    let t = &restored.tasks[&task];
    assert_eq!(restored.attempts_used(t), ROUND_LIMIT - 1);
    assert_eq!(restored.state(t, now()), State::Suspended);
    let paused = &restored.attempts["last"];
    assert!(paused.failure.is_none() && paused.suspended);
    assert_eq!(paused.checkpoint.as_deref(), Some(saved));
    rt.permitted(&job(&other, "handoff"), &restored)?;
    let ledger = rt.db.allowance("shared")?;
    assert_eq!((ledger.spent, ledger.billed_micros), (1, 0));
    assert!(ledger.outstanding.is_empty() && ledger.pending_work.is_empty());
    assert_eq!(rt.db.account_usage("shared")?.tokens.calls, 1);
    Ok(())
}

// Exercise the actual call boundary even if a bid was collected before a
// competing reservation. Scripted responses only, without starting a guest.
#[tokio::test]
async fn included_implementation_waits_for_exact_settlement_after_restart() -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let open = || {
        Runtime::new(
            Store::open(home.path().join("data"), who.clone())?,
            home.path().into(),
            None,
        )
    };
    let rt = open()?;
    let (p, task, [first, sibling, other]) = author_fixture(&rt, None)?;
    let v = rt.db.view(&p)?;
    let prompt = prompts::draft(&json!({"task":v.tasks[&task].work}), 256, false);
    let request = |b: &Binding, provider: Arc<dyn Provider>| Job {
        key: format!("{p}/work/{task}"),
        project: p.clone(),
        task: Some(task.clone()),
        agent: Some(workflow::identity(&who.id(), b)),
        start: now(),
        spec: digest(&v.spec),
        epoch: v.epoch,
        op: Operation::Implement {
            attempt: id(),
            score: 1,
        },
        provider: Some(provider),
        token: CancellationToken::new(),
    };
    let success = |b: &Binding| {
        request(
            b,
            Arc::new(Scripted {
                binding: b.clone(),
                name: "Fixture Worker".into(),
            }),
        )
    };
    for sent in [false, true] {
        let lost = request(
            &first,
            Arc::new(InterruptedRoute {
                binding: first.clone(),
                sent,
                wait_for_guest: None,
            }),
        );
        assert!(rt.generate(&lost, &prompt, true).await.is_err());
        let ledger = rt.db.allowance("shared")?;
        assert_eq!(ledger.pending_work.len(), usize::from(sent));
        assert_eq!(ledger.outstanding.len(), usize::from(sent));
    }
    let held = rt.db.allowance("shared")?;
    let (nonce, one) = held.outstanding.first_key_value().unwrap();
    assert_eq!((one.units, one.micros), (1, 0));
    drop(rt);

    let rt = open()?;
    rt.state.lock().adapters.clear();
    rt.state.lock().health = volunteers::reading(600);
    let settings = rt.settings();
    let mut holds = workflow::ImplementationHolds::new(&rt.db, &settings, &who.id());
    for b in [&first, &sibling] {
        let replay = success(b);
        let agent = replay.worker()?;
        assert!(holds.held(&p, &task, agent));
        assert!(!holds.held("another-project", &task, agent));
        assert!(!holds.held(&p, &task_id("route", 1, "other"), agent));
        assert!(!holds.held(&p, &task_id("route", 2, &v.tasks[&task].work.key), agent));
        assert!(exposure(&rt.db, b, true).is_ok());
        assert!(rt.generate(&replay, &prompt, true).await.is_err());
        assert!(replay.token.is_cancelled());
    }
    assert_eq!(rt.db.account_usage("shared")?.tokens.calls, 1);
    rt.generate(&success(&other), &prompt, true).await?;
    assert_eq!(rt.db.allowance("separate")?.spent, 1);
    assert_eq!(rt.db.allowance("shared")?, held);
    rt.settle_account("shared", nonce, one)?;
    // Successful turns release only their own guard. Further edits and
    // tool requests on the same task may immediately use the next unit.
    for _ in 0..2 {
        rt.generate(&success(&sibling), &prompt, true).await?;
    }
    let done = rt.db.allowance("shared")?;
    assert!(done.pending_work.is_empty() && done.outstanding.is_empty());
    assert_eq!((done.spent, done.billed_micros), (3, 0));
    Ok(())
}

struct CancelledAuthor(Binding);

#[async_trait]
impl Provider for CancelledAuthor {
    fn binding(&self) -> &Binding {
        &self.0
    }
    async fn generate(
        &self,
        _: &Prompt,
        cancel: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        stream(Update::Dispatched);
        cancel.cancel();
        bail!("interrupted after dispatch")
    }
}

async fn interrupted_implementation() -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let open = || {
        Runtime::new(
            Store::open(home.path().join("data"), who.clone())?,
            home.path().into(),
            None,
        )
    };
    let rt = open()?;
    let scratch = home.path().join("guests");
    std::fs::create_dir(&scratch)?;
    let (p, task, [first, sibling, other]) = author_fixture(&rt, Some(environment(&scratch)?))?;
    rt.state
        .lock()
        .adapters
        .insert(first.id.clone(), Arc::new(CancelledAuthor(first.clone())));
    next_job(&rt, &p, "Implementing").await?;
    let held = rt.db.allowance("shared")?;
    assert_eq!(held.outstanding.len(), 1);
    let v = rt.db.view(&p)?;
    assert_eq!(v.state(&v.tasks[&task], now()), State::Suspended);
    assert_eq!(v.attempts_used(&v.tasks[&task]), 0);
    drop(rt);

    let rt = open()?;
    rt.state.lock().adapters.clear();
    rt.state.lock().health = volunteers::reading(600);
    let enable = |b: &Binding| {
        rt.state.lock().adapters.insert(
            b.id.clone(),
            Arc::new(Scripted {
                binding: b.clone(),
                name: "Fixture Worker".into(),
            }),
        );
    };
    enable(&first);
    enable(&sibling);
    let blocked = rt.dashboard(Some(&p))?;
    assert!(blocked["bids"].as_array().unwrap().is_empty());
    assert!(blocked["waiting"][&task].to_string().contains("Reconcile"));
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    assert_eq!(rt.db.view(&p)?.attempts.len(), 1);

    enable(&other);
    let alternative = workflow::identity(&who.id(), &other);
    let ready = rt.dashboard(Some(&p))?;
    assert!(ready["waiting"][&task].is_null());
    assert_eq!(ready["bids"].as_array().unwrap().len(), 1);
    assert_eq!(ready["bids"][0]["agent"], alternative);
    next_job(&rt, &p, "Implementing").await?;
    let done = rt.db.view(&p)?;
    assert_eq!(done.attempts.len(), 2);
    assert_eq!(done.candidates.len(), 1);
    assert!(
        done.candidates
            .values()
            .next()
            .unwrap()
            .authors
            .contains(&alternative)
    );
    assert_eq!(rt.db.allowance("shared")?, held);
    let paid = rt.db.allowance("separate")?;
    assert_eq!((paid.spent, paid.billed_micros), (1, 0));
    Ok(())
}
