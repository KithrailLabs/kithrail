//! Two signed stores share a project, start independently, then exchange
//! records. The fake provider never opens a process or a connection.
use super::*;

const OURS: &str = "writer-z";
const THEIRS: &str = "writer-a";

struct Split {
    rt: Arc<Runtime>,
    peer: Store,
    job: Job,
    prompt: Prompt,
}

impl Split {
    fn new(home: &Path, provider: impl FnOnce(Binding) -> Arc<dyn Provider>) -> Result<Self> {
        let rt = Runtime::new(
            Store::open(home.join("local"), Identity::generate())?,
            home.into(),
            None,
        )?;
        let (p, task, [first, _, _]) = author_fixture(&rt, None)?;
        let peer = Store::open(home.join("peer"), Identity::generate())?;
        let invitation = rt.db.invite(
            &p,
            Grant {
                device: peer.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            600,
        )?;
        peer.join(&rt.db.identity().id(), &invitation)?;
        peer.ingest(&p, &rt.db.records(&p, &rt.db.record_ids(&p)?)?)?;
        let other = persistence::profile(&peer, &p, &first)?;
        let worker = workflow::identity(&rt.db.identity().id(), &first);
        persistence::start_attempt(&rt.db, &p, &task, &worker, OURS)?;
        persistence::start_attempt(&peer, &p, &task, &other, THEIRS)?;
        let v = rt.db.view(&p)?;
        assert_eq!(v.active(&task, now()).unwrap().id, OURS);
        assert_eq!(peer.view(&p)?.active(&task, now()).unwrap().id, THEIRS);
        let job = Job {
            key: format!("{p}/work/{task}"),
            project: p,
            task: Some(task.clone()),
            agent: Some(worker),
            start: now(),
            spec: digest(&v.spec),
            epoch: v.epoch,
            op: Operation::Implement {
                attempt: OURS.into(),
                score: 100_000,
            },
            provider: Some(provider(first)),
            token: CancellationToken::new(),
        };
        rt.state.lock().jobs.insert(job.key.clone(), job.clone());
        let prompt = prompts::draft(&json!({"task": v.tasks[&task].work}), 256, false);
        Ok(Self {
            rt,
            peer,
            job,
            prompt,
        })
    }

    fn heal(&self) -> Result<View> {
        let p = &self.job.project;
        let mut records = self.peer.records(p, &self.peer.record_ids(p)?)?;
        records.reverse();
        self.rt.db.ingest(p, &records)?;
        assert_eq!(self.rt.db.ingest(p, &records)?, 0);
        self.peer
            .ingest(p, &self.rt.db.records(p, &self.rt.db.record_ids(p)?)?)?;
        self.rt.db.rebuild(p)?;
        let view = self.rt.db.view(p)?;
        assert!(view.conflicts.is_empty(), "{:?}", view.conflicts);
        assert_eq!(digest(&view), digest(&self.peer.view(p)?));
        Ok(view)
    }
}

fn scripted(binding: Binding) -> Arc<dyn Provider> {
    Arc::new(Scripted {
        binding,
        name: "Fixture Worker".into(),
    })
}

#[tokio::test]
async fn a_live_peer_candidate_defers_turns_but_a_blocking_review_allows_correction() -> Result<()>
{
    let home = tempfile::tempdir()?;
    let split = Split::new(home.path(), scripted)?;
    let db = &split.rt.db;
    let p = &split.job.project;
    let reviewer = persistence::profile(db, p, &local(p, &["review"]))?;
    split.heal()?;
    let submit = |db: &Store, attempt: &str| {
        db.append(
            p,
            Action::Submit {
                attempt: attempt.into(),
                artifact: db.put(p, attempt.as_bytes())?,
                changes: Default::default(),
                coauthors: Default::default(),
                usage: Usage::default(),
                rebased_from: None,
            },
        )
    };
    submit(&split.peer, THEIRS)?;
    let pending = split.heal()?;
    let candidate = pending.attempts[THEIRS].result.clone().unwrap();
    assert!(split.job.implementation_displaced(&pending, now()));
    let mut obsolete = pending.clone();
    obsolete.candidates.get_mut(&candidate).unwrap().spec = digest("old spec");
    assert!(!split.job.implementation_displaced(&obsolete, now()));
    db.append(
        p,
        Action::Validate {
            candidate: candidate.clone(),
            checks: vec![Finding {
                check: "scope".into(),
                proof: digest("scope"),
                passed: true,
                failure: None,
            }],
        },
    )?;
    let mut reviewed = split.heal()?;
    assert!(split.job.implementation_displaced(&reviewed, now()));
    reviewed.candidates.get_mut(&candidate).unwrap().checks[0].passed = false;
    assert!(!split.job.implementation_displaced(&reviewed, now()));
    db.append(
        p,
        Action::Review {
            candidate: candidate.clone(),
            reviewer,
            approve: false,
            blocking: true,
            evidence: "The route ends at the wrong station and omits the boarding platform.".into(),
            reruns: Vec::new(),
            suggestion: None,
        },
    )?;
    let rejected = split.heal()?;
    assert_eq!(
        rejected.candidates[&candidate].gate(rejected.epoch, &rejected.spec),
        Gate::Rejected
    );
    assert!(!split.job.implementation_displaced(&rejected, now()));
    split.rt.generate(&split.job, &split.prompt, true).await?;
    submit(db, OURS)?;
    let done = split.heal()?;
    assert_eq!(done.candidates.len(), 2);
    assert!(done.attempts[OURS].result.is_some());
    assert!(!split.job.implementation_displaced(&done, now()));
    Ok(())
}

#[tokio::test]
async fn signed_claims_converge_and_release_only_the_displaced_writer() -> Result<()> {
    let home = tempfile::tempdir()?;
    let split = Split::new(home.path(), scripted)?;
    let rt = &split.rt;
    let job = &split.job;
    let v = split.heal()?;
    let at = now();
    let task = job.task_id()?;
    // Both started at the same score. The signed ID resolves the tie.
    assert_eq!(v.active(task, at).unwrap().id, THEIRS);
    assert!(job.implementation_displaced(&v, at));
    let mut rival = job.clone();
    rival.op = Operation::Implement {
        attempt: THEIRS.into(),
        score: 100_000,
    };
    rival.agent = Some(v.attempts[THEIRS].agent.clone());
    assert!(!rival.implementation_displaced(&v, at));
    rival.op = Operation::Validate {
        candidate: "independent".into(),
    };
    assert!(!rival.implementation_displaced(&v, at));
    let mut weaker = v.clone();
    weaker.attempts.get_mut(THEIRS).unwrap().score -= 1;
    assert!(!job.implementation_displaced(&weaker, at));
    let mut bid = v.clone();
    let other = bid.attempts.get_mut(THEIRS).unwrap();
    other.started = false;
    other.score += 1;
    assert!(!job.implementation_displaced(&bid, at));
    assert!(!job.implementation_displaced(&v, v.attempts[THEIRS].until));
    let mut expired = v.clone();
    expired.attempts.get_mut(THEIRS).unwrap().until = at;
    assert!(!job.implementation_displaced(&expired, at));
    let mut stale = v.clone();
    stale.attempts.get_mut(THEIRS).unwrap().epoch += 1;
    assert!(!job.implementation_displaced(&stale, at));
    let mut older = v.clone();
    older.tasks.get_mut(task).unwrap().round += 1;
    assert!(job.implementation_displaced(&older, at));

    rt.interrupt_obsolete(&job.project);
    assert!(job.token.is_cancelled());
    assert!(rt.db.allowance("shared")?.outstanding.is_empty());
    assert_eq!(rt.db.account_usage("shared")?.tokens.calls, 0);
    Ok(())
}

struct Waiting {
    binding: Binding,
    resume: Arc<Notify>,
    lost: bool,
}

#[async_trait]
impl Provider for Waiting {
    fn binding(&self) -> &Binding {
        &self.binding
    }

    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        stream(Update::Dispatched);
        self.resume.notified().await;
        if self.lost {
            bail!("reply lost after dispatch");
        }
        scripted(self.binding.clone())
            .generate(prompt, token, stream)
            .await
    }
}

#[tokio::test]
async fn healing_preserves_a_dispatched_reply_and_stops_before_a_second_charge() -> Result<()> {
    for lost in [false, true] {
        let home = tempfile::tempdir()?;
        let resume = Arc::new(Notify::new());
        let split = Split::new(home.path(), |binding| {
            Arc::new(Waiting {
                binding,
                resume: resume.clone(),
                lost,
            })
        })?;
        let rt = &split.rt;
        let job = &split.job;
        let p = &job.project;
        let mut turn = Box::pin(rt.generate(job, &split.prompt, true));
        assert!(futures_util::poll!(turn.as_mut()).is_pending());
        let held = rt.db.allowance("shared")?;
        assert_eq!(held.pending_work.len(), 1);
        let v = split.heal()?;
        rt.interrupt_obsolete(p);
        assert!(rt.defer_displaced(job, &v));
        assert!(!job.token.is_cancelled());
        assert_eq!(rt.db.allowance("shared")?, held);
        resume.notify_one();
        let reply = turn.await;
        if lost {
            assert!(reply.is_err());
            assert_eq!(rt.db.allowance("shared")?, held);
            continue;
        }
        let saved = rt.db.put(p, reply?.text.as_bytes())?;
        rt.db.append(
            p,
            Action::Checkpoint {
                attempt: OURS.into(),
                summary: "Saved the proposed passenger route.".into(),
                artifact: Some(saved.clone()),
                suspend: false,
                continued_from: None,
            },
        )?;
        let next = rt.generate(job, &split.prompt, true);
        let error = futures_util::FutureExt::now_or_never(next)
            .expect("no second request may reach the provider")
            .unwrap_err();
        assert!(job.token.is_cancelled());
        rt.interrupted(job, OURS, &error, job.token.is_cancelled());
        let v = split.heal()?;
        let paused = &v.attempts[OURS];
        assert!(paused.suspended && paused.failure.is_none());
        assert_eq!(paused.artifact.as_ref(), Some(&saved));
        assert_eq!(v.attempts_used(&v.tasks[job.task_id()?]), 0);
        let done = rt.db.allowance("shared")?;
        assert!(done.pending_work.is_empty() && done.outstanding.is_empty());
        assert_eq!((done.spent, done.billed_micros), (1, 0));
        assert_eq!(rt.db.account_usage("shared")?.tokens.calls, 1);
    }
    Ok(())
}
