//! Scripted discovery tests use no external services or model weights.
use super::*;

#[tokio::test]
async fn committed_work_interrupts_only_its_own_discovery_and_keeps_the_hold() -> Result<()> {
    use futures_util::FutureExt;

    enum Source {
        Direct,
        Issue,
        Funded,
    }

    for source in [Source::Direct, Source::Issue, Source::Funded] {
        let home = tempfile::tempdir()?;
        let db = Store::open(home.path().join("data"), Identity::generate())?;
        let mut spec = kithrail_project::example()?.0;
        spec.allowed_providers.insert("codex".into());
        let p = db.create(spec.clone())?;
        let rt = Runtime::new(db.clone(), home.path().into(), None)?;
        let mut setup = Assignment::new(spec.clone());
        setup.replicated_input = true;
        setup.discover = true;
        let binding = coverage::included(&p, "idle", &["discover", "plan"]);
        coverage::register(&db, &p, &setup, &binding)?;
        db.configure_allowance(
            "shared",
            kithrail_store::Allowance {
                capacity: 8,
                ..Default::default()
            },
        )?;
        rt.configure(Settings {
            contribution: enabled(),
            projects: Map::from([(p.clone(), setup)]),
            bindings: Map::from([(binding.id.clone(), binding.clone())]),
            ..Default::default()
        })?;
        let view = db.view(&p)?;
        let job = Job {
            key: format!("{p}/discover"),
            project: p.clone(),
            agent: Some(workflow::identity(&db.identity().id(), &binding)),
            task: None,
            spec: digest(&spec),
            epoch: view.epoch,
            start: now(),
            op: Operation::Discover {
                basis: view.maintenance_basis(now()).context("idle project")?,
            },
            provider: Some(Arc::new(PendingUse(binding))),
            token: CancellationToken::new(),
        };
        let other = Job {
            key: "other/discover".into(),
            project: "other".into(),
            token: CancellationToken::new(),
            ..job.clone()
        };
        let review = Job {
            key: format!("{p}/review/candidate"),
            op: Operation::Review {
                candidate: "candidate".into(),
            },
            token: CancellationToken::new(),
            ..job.clone()
        };
        rt.pressure(volunteers::reading(600));
        for j in [&job, &other, &review] {
            rt.state.lock().jobs.insert(j.key.clone(), j.clone());
        }
        // The adapter has signalled dispatch but has not returned any usage.
        let prompt = prompts::discover(&json!({"vision":spec.vision}), &[]);
        let mut turn = Box::pin(rt.generate(&job, &prompt, false));
        assert!(futures_util::poll!(turn.as_mut()).is_pending());
        let held = db.allowance("shared")?;
        assert_eq!(held.outstanding.len(), 1);
        assert_eq!(held.pending_work.len(), 1);
        let direct = |title: &str| Control::Objective {
            project: p.clone(),
            title: title.into(),
            priority: Priority::Directed,
            from_baseline: None,
            goal: None,
        };
        assert!(rt.control(direct(" ")).await.is_err());
        assert!(!job.token.is_cancelled());
        let title = "Check the boarding rule when all seats are taken";
        match source {
            Source::Issue => intake::tests::submit_fixture(&rt, &p, title, false).await?,
            Source::Direct => {
                rt.control(direct(title)).await?;
            }
            Source::Funded => {
                let create = |approval: Option<&str>| {
                    rt.farm_request(serde_json::from_value(json!({
                        "action":"create_held","approval":approval,
                        "draft":{"project":p,"title":title,"mode":"funded","priority":"directed"}
                    }))?)
                };
                let preview = create(None)?;
                assert!(!job.token.is_cancelled());
                assert_eq!(create(preview["approval"].as_str())?["applied"], true);
            }
        }
        assert!(job.token.is_cancelled());
        assert!(!other.token.is_cancelled() && !review.token.is_cancelled());
        assert!(
            turn.now_or_never()
                .expect("discovery still running")
                .is_err()
        );
        assert!(rt.state.lock().inflight.is_empty());
        assert_eq!(db.allowance("shared")?, held);
        assert_eq!(db.account_usage("shared")?.tokens.calls, 1);
        let stats = db.generation_stats(&p)?;
        assert_eq!((stats[0].interruptions, stats[0].failures), (1, 0));
        let view = db.view(&p)?;
        assert!(view.maintenance.is_empty());
        assert!(view.maintenance_basis(now()).is_none());
        assert_eq!(view.objectives.len(), 1);
        let objective = view.objectives.values().next().unwrap();
        assert!(goals::can_plan(&view, objective));
        let plan = Job {
            op: Operation::Plan {
                objective: objective.id.clone(),
                revision: objective.revision,
            },
            token: CancellationToken::new(),
            ..job
        };
        assert_eq!(
            rt.state.lock().farm.accepts(&view, &plan),
            !matches!(source, Source::Funded)
        );
    }
    Ok(())
}

struct DiscoveryProbe {
    binding: Binding,
    turns: Arc<Mutex<Vec<Id>>>,
}
const BAD_REFERENCE: &str = "discarded-reference-private";

#[async_trait]
impl Provider for DiscoveryProbe {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(
        &self,
        request: &Prompt,
        _: &CancellationToken,
        _: Stream,
    ) -> Result<Completion> {
        ensure!(
            !request.prompt.contains(BAD_REFERENCE),
            "a discarded reference reached another agent"
        );
        let mut calls = self.turns.lock();
        ensure!(calls.len() < 2, "unbounded discovery");
        let reference = if calls.is_empty() {
            BAD_REFERENCE
        } else {
            "A railway across a small valley"
        };
        calls.push(self.binding.model.clone());
        Ok(Completion{
            text:json!({"title":"Check station names for duplicates","reference":reference,
                "evidence":"The railway needs unique names. Compare the stop identifiers on the passenger timetable."}).to_string(),
            input:35,output:52,millis:10,peak_mib:0,
        })
    }
}

async fn run_turn(rt: &Arc<Runtime>) -> Result<()> {
    rt.dispatch()?;
    tokio::time::timeout(Duration::from_secs(45), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires real disposable VM support"]
async fn alternate_waits_for_idle_after_restart_then_commits_one_suggestion() -> Result<()> {
    let home = tempfile::tempdir()?;
    let scratch = home.path().join("scratch");
    std::fs::create_dir(&scratch)?;
    let db = Store::open(home.path().join("test.db"), Identity::generate())?;
    let p = db.create(project())?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    let first = local(&p, &["discover", "assist"]);
    let mut second = first.clone();
    second.id = "alternate".into();
    second.model = "qwen3-4b-q4".into();
    let Endpoint::Local { worker } = &mut second.endpoint else {
        unreachable!()
    };
    worker.model = second.model.clone();
    worker.weights.set_file_name("second-test-only.gguf");
    let mut assignment = Assignment::new(project()).with_validation();
    assignment.discover = true;
    let mut limits = enabled();
    limits.slots = 1;
    limits.idle_seconds = 600;
    rt.configure(Settings {
        contribution: limits,
        vm: Some(environment(&scratch)?),
        projects: Map::from([(p.clone(), assignment)]),
        bindings: Map::from([
            (first.id.clone(), first.clone()),
            (second.id.clone(), second.clone()),
        ]),
        ..Settings::default()
    })?;
    for (b, name) in [(&first, "Fixture Author"), (&second, "Fixture Alternate")] {
        let agent = prompts::agent(
            b,
            &db.identity().id(),
            Profile {
                name: name.into(),
                presentation: "neutral".into(),
                personality: None,
                avatar: Avatar::default(),
            },
        )?;
        db.append(&p, Action::Profile { agent })?;
    }
    let turns = Arc::new(Mutex::new(Vec::new()));
    let prepare = |rt: &Arc<Runtime>| {
        let mut state = rt.state.lock();
        state.health = Health {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            cores: 4,
            total_mib: 16_000,
            free_mib: 12_000,
            on_ac: Some(true),
            idle_secs: Some(601),
            ..Health::default()
        };
        for b in [&first, &second] {
            state.adapters.insert(
                b.id.clone(),
                Arc::new(DiscoveryProbe {
                    binding: b.clone(),
                    turns: turns.clone(),
                }),
            );
        }
    };
    prepare(&rt);
    let before = db.record_ids(&p)?;
    let basis = db
        .view(&p)?
        .discovery_basis()
        .context("initial opportunity")?;
    run_turn(&rt).await?;
    let status = rt.maintenance_status(&db.view(&p)?)?;
    assert_eq!(status["alternate"], true, "{status}");
    assert_eq!(status["outcome"]["outcome"], "unknown_reference");
    assert_eq!(before, db.record_ids(&p)?);
    assert_eq!(turns.lock().len(), 1);
    drop(rt);
    let resumed = Runtime::new(db.clone(), home.path().into(), None)?;
    prepare(&resumed);
    for idle in [None, Some(599)] {
        resumed.state.lock().health.idle_secs = idle;
        run_turn(&resumed).await?;
        assert_eq!(turns.lock().len(), 1, "retry ignored inactivity");
    }
    resumed.state.lock().health.idle_secs = Some(601);
    run_turn(&resumed).await?;
    let view = db.view(&p)?;
    assert_eq!(
        view.maintenance.len(),
        1,
        "{:?}",
        serde_json::to_value(&resumed.state.lock().feed)?
    );
    assert!(view.maintenance.contains_key(&basis));
    assert_eq!(db.record_ids(&p)?.len(), before.len() + 1);
    assert!(!serde_json::to_string(&view)?.contains(BAD_REFERENCE));
    assert!(std::fs::read_dir(&scratch)?.next().is_none());
    let actual = turns.lock();
    assert_eq!(actual.len(), 2);
    assert_ne!(actual[0], actual[1]);
    assert_eq!(
        view.agents[&view.maintenance[&basis].agent].model,
        actual[1]
    );
    Ok(())
}
