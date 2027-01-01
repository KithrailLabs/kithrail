//! The idle gate protects the guest resources on this machine even when
//! generation is elsewhere or a check needs no model at all.
use super::*;

fn reading(idle_secs: Option<u64>) -> Health {
    Health {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        on_ac: Some(true),
        free_mib: 8192,
        total_mib: 16384,
        cores: 4,
        idle_secs,
        ..Default::default()
    }
}

// A current-thread test deliberately never yields to the worker. Only
// admission and authorization run, with no VM, account or model file.
#[tokio::test]
async fn dispatch_and_revalidation_require_a_current_device_reading() -> Result<()> {
    use kithrail_store::{EnergyPlan, PhysicalLimits};
    // The dual-hold exercise needs one complete prepaid slice before UTC reset.
    let until_reset = 86_400 - now() % 86_400;
    if until_reset <= 20 {
        tokio::time::sleep(Duration::from_secs(until_reset + 1)).await;
    }
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("data"), Identity::generate())?;
    let p = db.create(project())?;
    let rt = Runtime::new(db, home.path().into(), None)?;
    rt.configure(Settings {
        contribution: enabled(),
        bindings: Map::from([("local".into(), local(&p, &["draft"]))]),
        projects: Map::from([(p.clone(), Assignment::new(project()))]),
        ..Default::default()
    })?;
    let power = |watts, daily_wh| PhysicalLimits {
        power: Some(EnergyPlan { watts, daily_wh }),
        peer_mib_per_minute: None,
    };
    let before = rt.physical_limits(None, None)?;
    let enabled = rt.physical_limits(before["expected"].as_str(), Some(power(480, 10)))?;
    let v = rt.db.view(&p)?;
    rt.pressure(reading(Some(900)));
    for stamp in [now() - 60, now() + 60] {
        rt.state.lock().sampled_at = stamp;
        rt.dispatch()?;
        assert!(rt.state.lock().jobs.is_empty());
        assert_eq!(rt.physical_limits(None, None)?["charged_ws"], 0);
        let snapshot = rt.dashboard(Some(&p))?;
        assert_eq!(snapshot["blocked"], physical::WAITING_FOR_READING);
        assert_eq!(snapshot["health"]["total_mib"], 0);
    }
    rt.pressure(reading(Some(900)));
    rt.dispatch()?;
    let job = rt
        .state
        .lock()
        .jobs
        .values()
        .next()
        .context("expected introduction")?
        .clone();
    assert!(matches!(job.op, Operation::Connect));
    rt.permitted(&job, &v)?;
    assert!(
        rt.physical_limits(None, None)?["charged_ws"]
            .as_u64()
            .unwrap()
            > 3600
    );
    for stamp in [now() - 60, now() + 60] {
        let probe = Job {
            token: CancellationToken::new(),
            ..job.clone()
        };
        rt.state.lock().sampled_at = stamp;
        assert_eq!(
            rt.permitted(&probe, &v).unwrap_err().to_string(),
            physical::WAITING_FOR_READING
        );
        assert!(probe.token.is_cancelled());
    }
    // Simulate the meter closing before the next monitor tick. Use the
    // encrypted store directly so the ordinary settings callback cannot
    // perform the cancellation being tested on behalf of dispatch.
    let exhausted = rt
        .db
        .configure_physical_limits(enabled["expected"].as_str().unwrap(), power(240, 1))?;
    assert_eq!(exhausted["can_compute"], false);
    assert!(!job.token.is_cancelled());
    rt.dispatch()?;
    assert!(job.token.is_cancelled());
    rt.pressure(reading(Some(900)));
    assert!(rt.permitted(&job, &v).is_err());
    rt.stop.cancel();
    Ok(())
}

#[tokio::test]
async fn activity_interrupts_automatic_guests_but_keeps_manual_checks() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = Store::open(tmp.path().join("data"), Identity::generate())?;
    let rt = Runtime::new(db, tmp.path().into(), None)?;
    let plan = Operation::Plan {
        objective: "goal".into(),
        revision: 1,
    };
    let check = Operation::Validate {
        candidate: "proposal".into(),
    };
    let publish = Operation::Publish {
        candidate: "approved".into(),
    };
    let edit = Operation::Implement {
        attempt: "draft".into(),
        score: 100,
    };
    let review = Operation::Review {
        candidate: "proposal".into(),
    };
    let assist = Operation::Assist {
        message: "request".into(),
    };
    let discover = Operation::Discover {
        basis: "vision".into(),
    };
    for idle_seconds in [600, 17, 0] {
        let mut settings = enabled();
        settings.idle_seconds = idle_seconds;
        rt.state.lock().settings.contribution = settings;
        for sample in [Some(0), None, Some(16), Some(17), Some(599), Some(600)] {
            let operations = [
                (plan.clone(), true),
                (check.clone(), true),
                (edit.clone(), true),
                (review.clone(), true),
                (discover.clone(), true),
                (assist.clone(), true),
                (Operation::Baseline, false),
                (publish.clone(), false),
                (Operation::Connect, false),
            ];
            for (op, automatic) in operations {
                let job = Job {
                    key: "work".into(),
                    project: "project".into(),
                    agent: None,
                    task: None,
                    spec: "inputs".into(),
                    epoch: 1,
                    start: now(),
                    op,
                    provider: None,
                    token: CancellationToken::new(),
                };
                rt.state.lock().jobs.insert(job.key.clone(), job.clone());
                rt.pressure(reading(sample));
                let should_stop =
                    automatic && idle_seconds > 0 && sample.is_none_or(|n| n < idle_seconds as u64);
                assert_eq!(
                    job.token.is_cancelled(),
                    should_stop,
                    "{:?} {idle_seconds} {sample:?}",
                    job.op
                );
            }
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires a private guest, no inference or external account"]
async fn validation_waits_stops_and_resumes_without_an_attached_provider() -> Result<()> {
    check_interruption(Interruption::DuringBoot).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires a private guest and a disposable local Git fixture"]
async fn validation_waits_stops_and_resumes_during_the_second_guest_check() -> Result<()> {
    check_interruption(Interruption::DuringCheck).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires a private guest and a disposable local Git fixture, no model or external account"]
async fn daily_energy_exhaustion_stops_validation_and_survives_restart() -> Result<()> {
    check_interruption(Interruption::DailyEnergy).await
}

enum Interruption {
    DuringBoot,
    DuringCheck,
    DailyEnergy,
}

async fn check_interruption(interruption: Interruption) -> Result<()> {
    use kithrail_project::{ChangeSet, Edit, Proposal};
    let during_check = !matches!(interruption, Interruption::DuringBoot);
    let energy = matches!(interruption, Interruption::DailyEnergy);
    let tmp = tempfile::tempdir()?;
    let guests = tmp.path().join("guests");
    std::fs::create_dir(&guests)?;
    let db = Store::open(tmp.path().join("data"), Identity::generate())?;
    let mut spec = project();
    let checkout = tmp.path().join("checkout");
    let mut roots = Map::new();
    let mut edits = vec![];
    if during_check {
        std::fs::create_dir(&checkout)?;
        git(&checkout, &["init", "-q", "-b", "main"])?;
        std::fs::write(checkout.join("route.txt"), "Alder\n")?;
        git(&checkout, &["add", "route.txt"])?;
        git(&checkout, &["commit", "-qm", "A single station"])?;
        spec.repos.push(Repository {
            name: "rail".into(),
            remote: "local/rail".into(),
            branch: "main".into(),
            revision: git(&checkout, &["rev-parse", "HEAD"])?,
            inputs: vec!["route.txt".into()],
            writable: vec!["route.txt".into()],
            generated: vec![],
            excluded: vec![],
        });
        // Leave a dirty host file. The second guest must see clean scratch
        // space and the signed proposal, even after an interrupted check.
        std::fs::write(checkout.join("route.txt"), "private")?;
        roots.insert("rail".into(), checkout.clone());
        edits.push(Edit {
            repo: "rail".into(),
            path: "route.txt".into(),
            content: "Alder to Birch\n".into(),
            remove: false,
        });
        for (name, script) in [
            (
                "fresh",
                "test ! -e /tmp/first-run; echo checked >/tmp/first-run; cat route.txt",
            ),
            (
                "slow",
                if energy {
                    "test -f /tmp/first-run; sleep 20; cat route.txt"
                } else {
                    "test -f /tmp/first-run; sleep 6; cat route.txt"
                },
            ),
        ] {
            spec.checks.push(Check {
                name: name.into(),
                repo: "rail".into(),
                argv: vec!["sh".into(), "-ec".into(), script.into()],
                visual: false,
                expected_stdout: Some("Alder to Birch".into()),
                capture_after_stdout: None,
            });
        }
    }
    let project = db.create(spec.clone())?;
    let rt = Runtime::new(db.clone(), tmp.path().into(), None)?;
    let mut assignment = Assignment::new(spec.clone()).with_validation();
    assignment.roots = roots.clone();
    rt.configure(Settings {
        vm: Some(environment(&guests)?),
        contribution: Contribution {
            enabled: true,
            ..Default::default()
        },
        projects: Map::from([(project.clone(), assignment.clone())]),
        ..Default::default()
    })?;
    // Plain environment enrollment cannot silently change an existing
    // device-wide idle setting. Explicit choices require validation access.
    let enroll = |validation: bool, while_active: Option<bool>| Control::SetupEnvironment {
        expected_limits: None,
        project: project.clone(),
        approved_spec: digest(&spec),
        validation,
        while_active,
        roots: roots.clone(),
        replicated: false,
    };
    assert!(rt.control(enroll(false, Some(true))).await.is_err());
    assert_eq!(rt.settings().contribution.idle_seconds, 600);
    rt.control(enroll(true, Some(true))).await?;
    assert_eq!(rt.settings().contribution.idle_seconds, 0);
    rt.control(enroll(true, None)).await?;
    assert_eq!(rt.settings().contribution.idle_seconds, 0);
    rt.control(enroll(true, Some(false))).await?;
    assert_eq!(rt.settings().contribution.idle_seconds, 600);
    assert!(rt.settings().bindings.is_empty());
    let skill = if during_check { "implement" } else { "draft" };
    let author = prompts::agent(
        &assignment.scoped(&local(&project, &[skill])),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    let goal = if during_check {
        "Change route.txt to say Alder to Birch"
    } else {
        "Describe the route between the two stations"
    };
    db.append(
        &project,
        Action::Profile {
            agent: author.clone(),
        },
    )?;
    db.append(
        &project,
        Action::Objective {
            id: "goal".into(),
            title: goal.into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    db.append(
        &project,
        Action::Plan {
            objective: "goal".into(),
            revision: 1,
            tasks: prompts::rule_plan(goal, &prompts::rules(goal), &spec)?,
        },
    )?;
    let task = db.view(&project)?.tasks.keys().next().unwrap().clone();
    let change = ChangeSet::create(&rt.tree(&db.view(&project)?).await?, &task, Proposal {
        summary:"The valley train stops first at Alder station. It follows the river north and ends its journey at Birch station.".into(),
        edits,
    })?;
    let artifact = db.put(&project, &serde_json::to_vec(&change)?)?;
    db.append(
        &project,
        Action::Claim {
            basis: None,
            task: task.clone(),
            attempt: "draft".into(),
            agent: author.id(),
            score: 12000,
            until: now() + 300,
        },
    )?;
    db.append(
        &project,
        Action::Start {
            attempt: "draft".into(),
        },
    )?;
    db.append(
        &project,
        Action::Submit {
            rebased_from: None,
            attempt: "draft".into(),
            artifact,
            changes: change.repositories(),
            coauthors: Default::default(),
            usage: Usage::default(),
        },
    )?;
    let candidate = db.view(&project)?.candidates.keys().next().unwrap().clone();
    let reason = || -> Result<Value> {
        Ok(rt.dashboard(Some(&project))?["validation_queue"][&candidate]["reason"].clone())
    };
    let pending = || -> Result<()> {
        assert!(rt.state.lock().jobs.is_empty());
        assert!(std::fs::read_dir(&guests)?.next().is_none());
        assert!(db.view(&project)?.candidates[&candidate].checks.is_empty());
        assert_eq!(reason()?, "Waiting for inactivity");
        Ok(())
    };
    for idle in [Some(0), None, Some(599)] {
        rt.pressure(reading(idle));
        rt.dispatch()?;
        pending()?;
    }
    // Exercise cancellation at both startup and during a real second command.
    rt.pressure(reading(Some(600)));
    assert_eq!(reason()?, "Queued for validation on this computer");
    // A validator has no model but its private guest still needs a disk.
    {
        let mut state = rt.state.lock();
        let live = reservations::Load {
            memory_mib: 8192,
            disk_mib: 2048,
        };
        let held = reservations::Load {
            memory_mib: 0,
            disk_mib: 2048,
        };
        assert!(state.reservations.acquire("another-guest", live, held));
    }
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    assert!(
        reason()?
            .as_str()
            .unwrap()
            .contains("disk space, 0 MiB available")
    );
    rt.state.lock().reservations.release("another-guest");
    assert_eq!(reason()?, "Queued for validation on this computer");
    rt.state.lock().focus.policy.projects = kithrail_scheduler::focus::Mode::Full { project: id() };
    assert_eq!(reason()?, "Outside project focus on this computer");
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    rt.state.lock().focus.policy.projects = kithrail_scheduler::focus::Mode::Dynamic;
    if energy {
        drop(db);
        return exhaust_daily_energy(rt, &project, &candidate, &checkout).await;
    }
    rt.dispatch()?;
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let ready = if during_check {
                rt.state
                    .lock()
                    .progress
                    .values()
                    .any(|p| p.step.as_deref() == Some("Running check 2 of 2"))
            } else {
                std::fs::read_dir(&guests)?.next().is_some()
            };
            if ready {
                break;
            }
            ensure!(
                !rt.state.lock().jobs.is_empty(),
                "the guest did not reach the requested phase"
            );
            volunteers::sample_while_idle(&rt, 600);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if during_check {
            tokio::time::sleep(Duration::from_millis(500)).await;
            ensure!(
                !rt.state.lock().jobs.is_empty(),
                "the long check finished too early"
            );
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let started = std::time::Instant::now();
    rt.pressure(reading(Some(0)));
    assert!(
        rt.state
            .lock()
            .jobs
            .values()
            .all(|job| job.token.is_cancelled())
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        while !rt.state.lock().jobs.is_empty() || std::fs::read_dir(&guests)?.next().is_some() {
            rt.dispatch()?;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    println!("Guest and validation dropped in {:?}", started.elapsed());
    rt.dispatch()?;
    pending()?;
    rt.pressure(reading(Some(600)));
    rt.dispatch()?;
    tokio::time::timeout(Duration::from_secs(90), async {
        while !rt.state.lock().jobs.is_empty() {
            volunteers::sample_while_idle(&rt, 600);
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await?;
    let view = db.view(&project)?;
    assert_eq!(
        view.candidates[&candidate].checks.len(),
        spec.checks.len().max(1),
        "{:?}",
        rt.state.lock().feed
    );
    assert!(view.candidates[&candidate].checks.iter().all(|c| c.passed));
    rt.verify(&view, &view.candidates[&candidate])?;
    if during_check {
        assert_eq!(
            std::fs::read_to_string(checkout.join("route.txt"))?,
            "private"
        );
    }
    assert_eq!(view.attempts.len(), 1);
    assert!(std::fs::read_dir(&guests)?.next().is_none());
    Ok(())
}

async fn exhaust_daily_energy(
    rt: Arc<Runtime>,
    project: &str,
    candidate: &str,
    checkout: &Path,
) -> Result<()> {
    use kithrail_store::{EnergyPlan, PhysicalLimits};
    let home = rt.home.clone();
    let guests = home.join("guests");
    let who = rt.db.identity().clone();
    let limits = |daily_wh| PhysicalLimits {
        power: Some(EnergyPlan {
            watts: 240,
            daily_wh,
        }),
        peer_mib_per_minute: None,
    };
    // Avoid mixing two UTC allowances. Do not change either host clock.
    let until_reset = 86_400 - now() % 86_400;
    if until_reset <= 75 {
        tokio::time::sleep(Duration::from_secs(until_reset + 1)).await;
    }
    let before = rt.physical_limits(None, None)?;
    rt.physical_limits(before["expected"].as_str(), Some(limits(1)))?;
    rt.pressure(reading(Some(900)));
    let monitor = tokio::spawn(rt.clone().monitor_with(|_| || reading(Some(900))));
    let started = std::time::Instant::now();
    rt.dispatch()?;
    let job = rt
        .state
        .lock()
        .jobs
        .values()
        .next()
        .context("missing validation")?
        .clone();
    assert!(matches!(job.op, Operation::Validate { .. }));
    let paid = rt.physical_limits(None, None)?;
    assert_eq!(paid["charged_ws"], 3600);
    assert_eq!(paid["remaining_ws"], 0);
    assert_eq!(paid["can_compute"], true);
    let mut ran_check = false;
    tokio::time::timeout(Duration::from_secs(16), async {
        while !job.token.is_cancelled() {
            {
                let state = rt.state.lock();
                ensure!(
                    state.jobs.contains_key(&job.key),
                    "validation finished before exhaustion"
                );
                ran_check |= state
                    .progress
                    .get(&job.key)
                    .is_some_and(|p| p.step.as_deref() == Some("Running check 2 of 2"));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let stopped = started.elapsed();
    ensure!(
        ran_check && stopped < Duration::from_secs(15),
        "expected preemption inside the second guest check"
    );
    assert_eq!(rt.physical_limits(None, None)?["can_compute"], false);
    tokio::time::timeout(Duration::from_secs(10), async {
        while !rt.state.lock().jobs.is_empty() || std::fs::read_dir(&guests)?.next().is_some() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let released = started.elapsed();
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    assert!(rt.db.view(project)?.candidates[candidate].checks.is_empty());
    rt.stop.cancel();
    tokio::time::timeout(Duration::from_secs(2), monitor).await??;
    drop(job);
    drop(rt);

    let db = Store::open(home.join("data"), who)?;
    let rt = Runtime::new(db, home, None)?;
    rt.pressure(reading(Some(900)));
    let held = rt.physical_limits(None, None)?;
    assert_eq!(held["charged_ws"], 3600);
    assert_eq!(held["remaining_ws"], 0);
    assert_eq!(held["can_compute"], false);
    assert!(held["prepaid_until"].is_null());
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    let status = rt.dashboard(Some(project))?;
    assert_eq!(status["blocked"], "Daily electricity allowance exhausted");
    assert_eq!(status["automatic_guest_blocked"], status["blocked"]);
    // This is a new local test policy. No automatic refill on restart.
    let raised = rt.physical_limits(held["expected"].as_str(), Some(limits(5)))?;
    assert_eq!(raised["charged_ws"], 3600);
    assert_eq!(raised["can_compute"], true);
    rt.dispatch()?;
    assert_eq!(rt.state.lock().jobs.len(), 1);
    assert_eq!(rt.physical_limits(None, None)?["charged_ws"], 7200);
    let monitor = tokio::spawn(rt.clone().monitor_with(|_| || reading(Some(900))));
    tokio::time::timeout(Duration::from_secs(55), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    rt.stop.cancel();
    tokio::time::timeout(Duration::from_secs(2), monitor).await??;
    let view = rt.db.view(project)?;
    let change = &view.candidates[candidate];
    assert_eq!(change.checks.len(), 2);
    assert!(change.checks.iter().all(|check| check.passed));
    rt.verify(&view, change)?;
    assert_eq!(view.attempts.len(), 1);
    assert_eq!(
        std::fs::read_to_string(checkout.join("route.txt"))?,
        "private"
    );
    assert!(std::fs::read_dir(&guests)?.next().is_none());
    let total = rt.physical_limits(None, None)?["charged_ws"]
        .as_u64()
        .unwrap();
    assert!((10_800..=18_000).contains(&total));
    println!(
        "KITHRAIL_ENERGY {}",
        json!({
            "stopped_ms": stopped.as_millis(), "released_ms": released.as_millis(),
            "restart_denied": true, "charged_ws": total, "verified_checks": change.checks.len()
        })
    );
    Ok(())
}

#[test]
fn independent_review_charges_the_larger_phase_until_the_job_finishes() {
    use workflow::{Residency, job_load, model_memory};
    let reviewer = local("review", &["review"]);
    let model = model_memory(&reviewer);
    assert!(model > 1024 && model < 65536);
    for guest in [1024, model as u32 + 512] {
        let vm = Limits {
            memory_mib: guest,
            disk_mib: 4096,
            ..Default::default()
        };
        let size = |kind| job_load(Some(&reviewer), Some(&vm), kind);
        let mut peak = size(Residency::Review);
        assert_eq!(peak.memory_mib, model.max(u64::from(guest)));
        assert_eq!(peak.disk_mib, 4096);
        assert_eq!(
            size(Residency::Concurrent).memory_mib,
            model + u64::from(guest)
        );
        assert_eq!(
            job_load(None, Some(&vm), Residency::Review).memory_mib,
            u64::from(guest)
        );
        let mut budget = reservations::Reservations::default();
        let live = peak;
        peak.memory_mib -= 1;
        assert!(!budget.acquire("too-small", peak, live));
        assert!(budget.acquire("review", live, live));
        assert!(!budget.acquire("second", live, live));
        budget.release("review");
        assert!(budget.acquire("second", live, live));
    }
}
