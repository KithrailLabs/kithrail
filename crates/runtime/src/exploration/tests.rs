use super::*;
use kithrail_identity::Identity;
use kithrail_scheduler::{Capacity, Funding, WorkStep};

fn plan(db: &Store) -> Result<Id> {
    let p = db.create(ProjectSpec::observe(
        "Assignment test",
        "Prepare independent documents",
    ))?;
    for i in 0..5 {
        let agent = Agent {
            node: db.identity().id(),
            provider: "local".into(),
            model: format!("fixture-{i}"),
            family: format!("family-{i}"),
            context: 8192,
            generation: None,
            weight_license: None,
            capabilities: ["implement".into()].into(),
            profile: Profile {
                name: format!("Fixture Participant {i}"),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
                personality: None,
            },
        };
        db.append(&p, Action::Profile { agent })?;
    }
    db.append(
        &p,
        Action::Objective {
            id: "docs".into(),
            title: "Write short examples".into(),
            revision: 1,
            priority: Priority::Directed,
        },
    )?;
    let tasks = (0..15)
        .map(|i| Work {
            key: format!("t{i}"),
            title: format!("Write example {i}"),
            domain: "docs".into(),
            criteria: vec!["One paragraph".into()],
            risk: Risk::Routine,
            needs: Needs::default(),
            depends: vec![],
        })
        .collect();
    db.append(
        &p,
        Action::Plan {
            objective: "docs".into(),
            revision: 1,
            tasks,
        },
    )?;
    Ok(p)
}

type RankedJobs = Vec<(DispatchRank, Job)>;

fn pool(rt: &Runtime, p: &str) -> Result<(Map<Offers>, RankedJobs)> {
    let v = rt.db.view(p)?;
    let agents: Vec<_> = v
        .agents
        .values()
        .map(|a| {
            (
                a.clone(),
                Capacity {
                    authorized: true,
                    available: true,
                    isolated: true,
                    funding: Some(Funding::LOCAL),
                    architecture: "aarch64".into(),
                    tools: Default::default(),
                    cores: 2,
                    ram_mib: 2048,
                    disk_mib: 2048,
                    gpu: false,
                    token_limit: 4096,
                    seconds: 500,
                },
            )
        })
        .collect();
    let ticket = rt.state.lock().exploration.ticket(&rt.db, p)?;
    let mut pass = Offers::new(&v, ticket);
    let at = now();
    let bids = pass.queue(|slot| kithrail_scheduler::queue(&v, &agents, at, slot));
    let choices = bids
        .into_iter()
        .map(|b| {
            let rank = DispatchRank::work(
                &v.objectives["docs"],
                at,
                WorkStep::Implement { score: b.score },
            );
            let job = Job {
                key: format!("{p}/work/{}", b.task),
                project: p.into(),
                task: Some(b.task),
                agent: Some(b.agent),
                spec: digest(&v.spec),
                epoch: v.epoch,
                start: at,
                op: Operation::Implement {
                    attempt: id(),
                    score: b.score,
                },
                token: CancellationToken::new(),
                provider: None,
            };
            (rank, job)
        })
        .collect();
    Ok(([(p.into(), pass)].into(), choices))
}

fn reserve(
    rt: &Runtime,
    passes: &mut Map<Offers>,
    jobs: &[(DispatchRank, Job)],
    i: usize,
    sampled: bool,
) -> Result<Job> {
    let t = task_id("docs", 1, &format!("t{i}"));
    let index = jobs
        .iter()
        .position(|(_, j)| j.task.as_ref() == Some(&t))
        .unwrap();
    let mut state = rt.state.lock();
    let pick = state
        .exploration
        .pick(&rt.db, passes, jobs, index)?
        .unwrap();
    assert_eq!(pick.sample.is_some(), sampled);
    let mut job = jobs[pick.index].1.clone();
    assert_eq!(job.task_id()?, t);
    state.exploration.reserve(pick, &mut job);
    drop(state);
    let Operation::Implement { attempt, score } = &job.op else {
        unreachable!()
    };
    rt.event(
        &job.project,
        Action::Claim {
            task: t,
            agent: job.worker()?.into(),
            attempt: attempt.clone(),
            score: *score,
            until: now() + 180,
            basis: None,
        },
    )?;
    Ok(job)
}

fn attempt(j: &Job) -> &str {
    let Operation::Implement { attempt, .. } = &j.op else {
        unreachable!()
    };
    attempt
}

fn suspend(rt: &Runtime, p: &str, a: &str) -> Result<()> {
    rt.event(
        p,
        Action::Checkpoint {
            attempt: a.into(),
            summary: "Paused for the fixture.".into(),
            artifact: None,
            suspend: true,
            continued_from: None,
        },
    )?;
    Ok(())
}

#[tokio::test]
async fn simultaneous_slots_arbitration_restart_and_restore_preserve_the_bound() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("local.sqlite");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let p = plan(&db)?;
    let other = db.create(ProjectSpec::observe("Other", "Separate project"))?;
    let rt = Runtime::new(db, dir.path().into(), None)?;
    for i in 0..9 {
        let (mut passes, jobs) = pool(&rt, &p)?;
        let j = reserve(&rt, &mut passes, &jobs, i, false)?;
        assert!(rt.start_implementation(&j, attempt(&j))?);
        suspend(&rt, &p, attempt(&j))?;
    }
    let summary = rt.dashboard(Some(&p))?["exploration"].clone();
    assert_eq!(summary["eligible_starts"], 9);
    assert_eq!(summary["sampled_starts"], 0);
    assert_eq!(summary["ready"], true);
    assert_eq!(
        rt.dashboard(Some(&other))?["exploration"]["eligible_starts"],
        0
    );

    let backup = dir.path().join("private-copy");
    rt.db.backup(&backup)?;
    let copy = Store::open_backup(&backup, who.clone())?;
    copy.prepare_restore()?;
    assert!(copy.local::<Ledger>(&key(&copy, &p))?.is_none());
    drop(copy);

    let (mut passes, jobs) = pool(&rt, &p)?;
    // Reusing an earlier started task cannot draw or earn credit.
    let index = jobs
        .iter()
        .position(|(_, j)| j.task_id().unwrap() == task_id("docs", 1, "t0"))
        .unwrap();
    assert!(
        rt.state
            .lock()
            .exploration
            .pick(&rt.db, &mut passes, &jobs, index)?
            .is_none()
    );
    let lost = reserve(&rt, &mut passes, &jobs, 9, true)?;
    let rival = "stronger";
    rt.event(
        &p,
        Action::Claim {
            task: lost.task_id()?.into(),
            agent: lost.worker()?.into(),
            attempt: rival.into(),
            score: 1_000_000,
            until: now() + 180,
            basis: None,
        },
    )?;
    assert!(!rt.start_implementation(&lost, attempt(&lost))?);
    suspend(&rt, &p, rival)?;
    suspend(&rt, &p, attempt(&lost))?;
    rt.state.lock().exploration.release(&lost);
    assert_eq!(rt.dashboard(Some(&p))?["exploration"], summary);

    // Crash before Start. Runtime startup suspends the orphaned claim.
    let (mut passes, jobs) = pool(&rt, &p)?;
    let abandoned = reserve(&rt, &mut passes, &jobs, 9, true)?;
    assert_eq!(rt.dashboard(Some(&p))?["exploration"]["reserved"], true);
    drop(rt);
    let reopen = || {
        Runtime::new(
            Store::open_existing(&path, who.clone())?,
            dir.path().into(),
            None,
        )
    };
    let rt = reopen()?;
    assert!(rt.db.view(&p)?.attempts[attempt(&abandoned)].suspended);
    assert_eq!(rt.dashboard(Some(&p))?["exploration"], summary);

    // Four available bindings from the same view. Delay every Start until
    // the renderer and a competing dispatch have seen the pending draw.
    let (mut passes, mut jobs) = pool(&rt, &p)?;
    let (mut stale, old_jobs) = pool(&rt, &p)?;
    let mut chosen = vec![];
    for i in 9..13 {
        let j = reserve(&rt, &mut passes, &jobs, i, i == 9)?;
        jobs.retain(|(_, other)| j.agent != other.agent && j.task != other.task);
        chosen.push(j);
        assert!(pool(&rt, &p)?.0[&p].ticket().is_none());
    }
    for job in chosen.iter().rev() {
        assert!(rt.start_implementation(job, attempt(job))?);
    }
    let status = rt.dashboard(Some(&p))?["exploration"].clone();
    assert_eq!(status["eligible_starts"], 13);
    assert_eq!(status["sampled_starts"], 1);
    assert_eq!(status["last_sampled_attempt"], attempt(&chosen[0]));
    assert_eq!(status["reserved"], false);
    let other = reserve(&rt, &mut stale, &old_jobs, 13, false)?;
    assert!(rt.start_implementation(&other, attempt(&other))?);

    // Failed event append rolls back a simultaneous local mutation.
    assert!(
        rt.db
            .append_start_with_local(
                &p,
                attempt(&other),
                &key(&rt.db, &p),
                |_, l: &mut Ledger| {
                    l.sampled_starts = 100;
                    Ok(())
                }
            )
            .is_err()
    );
    drop(rt);
    let rt = reopen()?;
    let resumed = rt.dashboard(Some(&p))?["exploration"].clone();
    assert_eq!(resumed["eligible_starts"], 14);
    assert_eq!(resumed["sampled_starts"], 1);
    assert_eq!(resumed["ready"], false);
    assert_eq!(resumed["last_sampled_attempt"], attempt(&chosen[0]));

    // Redirecting the same objective cannot mint another set of credits,
    // even if the new plan renames its tasks.
    for revision in 2..=4 {
        rt.event(
            &p,
            Action::Objective {
                id: "docs".into(),
                title: format!("Revised examples {revision}"),
                revision,
                priority: Priority::Directed,
            },
        )?;
        let mut work = rt.db.view(&p)?.tasks[&task_id("docs", 1, "t0")]
            .work
            .clone();
        work.key = format!("new{revision}");
        let task = task_id("docs", revision, &work.key);
        rt.event(
            &p,
            Action::Plan {
                objective: "docs".into(),
                revision,
                tasks: vec![work],
            },
        )?;
        let v = rt.db.view(&p)?;
        assert!(!exploration::fresh(&v, &v.tasks[&task]));
        let (mut passes, jobs) = pool(&rt, &p)?;
        let index = jobs
            .iter()
            .position(|(_, j)| j.task_id().unwrap() == task)
            .unwrap();
        assert!(
            rt.state
                .lock()
                .exploration
                .pick(&rt.db, &mut passes, &jobs, index)?
                .is_none()
        );
    }
    Ok(())
}
