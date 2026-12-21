use super::*;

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
#[ignore = "requires a private VM, scripted local provider and temporary encrypted profiles"]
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
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let scratch = home.path().join("guests");
    std::fs::create_dir(&scratch)?;
    let skills = ["plan", "implement"];
    start(&rt, &incident, environment(&scratch)?, &skills)?;
    let mut settings = rt.settings();
    settings.contribution.slots = 1;
    let mut binding = local(&incident, &skills);
    for p in [&paused, &ideas] {
        binding.projects.insert(p.to_owned());
        settings.projects.insert(
            p.to_owned(),
            Assignment::new(db.view(p)?.spec).with_validation(),
        );
    }
    settings
        .bindings
        .insert(binding.id.clone(), binding.clone());
    rt.configure(settings)?;
    let agent = prompts::agent(
        &binding,
        &db.identity().id(),
        Profile {
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    for p in [&paused, &ideas, &incident] {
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
    // cannot strand the other project's human-directed work.
    rt.set_focus(focused.revision(), initial)?;
    next_job(&rt, &ideas, "Planning").await?;
    let report = rt.project_focus(None)?;
    assert_eq!(report["last"]["project"], ideas);
    assert_eq!(report["last"]["kind"], "directed");
    let view = db.view(&ideas)?;
    assert!(view.objectives["directions"].planned);
    assert_eq!(view.objectives.values().filter(|o| !o.planned).count(), 7);
    assert!(!db.view(&paused)?.objectives["price"].planned);
    assert!(
        db.view(&incident)?
            .candidates
            .values()
            .all(|c| c.reviews.is_empty())
    );
    Ok(())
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
