use super::*;
use kithrail_project::{ChangeSet, Edit, Proposal};

mod included;

pub(super) fn reading(idle: u64) -> Health {
    Health {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cores: 4,
        total_mib: 16384,
        free_mib: 8192,
        on_ac: Some(true),
        idle_secs: Some(idle),
        ..Default::default()
    }
}

// These guest fixtures drive the scheduler without the background monitor.
// Keep supplying the chosen idle condition until the test changes it.
pub(super) fn sample_while_idle(rt: &Runtime, idle: u64) {
    if now() > rt.state.lock().sampled_at {
        rt.pressure(reading(idle));
    }
}

fn node(root: &Path, name: &str) -> Result<Arc<Runtime>> {
    let home = root.join(name);
    std::fs::create_dir_all(home.join("guests"))?;
    Runtime::new(
        Store::open(home.join("data"), Identity::generate())?,
        home,
        None,
    )
}

fn request(p: &str) -> ComputeRequest {
    ComputeRequest {
        project: p.into(),
        cores: 1,
        minutes: 60,
        review: false,
    }
}

fn sync(source: &Runtime, dest: &Runtime, p: &str) -> Result<()> {
    dest.db.update(p, &source.db.charter(p)?)?;
    dest.db
        .ingest(p, &source.db.records(p, &source.db.record_ids(p)?)?)?;
    for key in source.db.object_ids(p)? {
        assert_eq!(dest.db.put(p, &source.db.get(p, &key)?)?, key);
    }
    Ok(())
}

pub(super) fn offer(rt: &Runtime, p: &str) -> Result<Id> {
    let q = request(p);
    let preview = rt.preview_compute(q.clone())?;
    assert_eq!(preview["model_mib"], 0);
    assert_eq!(preview["reviewers"], json!({}));
    assert_eq!(preview["request"]["minutes"], 60);
    let key = preview["approval"].as_str().unwrap();
    assert!(
        rt.offer_compute(
            ComputeRequest {
                minutes: 61,
                ..q.clone()
            },
            key
        )
        .is_err()
    );
    assert!(
        rt.offer_compute(
            ComputeRequest {
                review: true,
                ..q.clone()
            },
            key
        )
        .is_err()
    );
    assert!(
        rt.offer_compute(
            ComputeRequest {
                cores: 0,
                ..q.clone()
            },
            key
        )
        .is_err()
    );
    rt.offer_compute(q, key)?;
    assert!(!rt.settings().contribution.enabled);
    assert!(rt.settings().bindings.is_empty());
    assert!(rt.contribution(enabled(), None, None).is_err());
    Ok(key.to_owned())
}

fn join(owner: &Runtime, volunteer: &Runtime, p: &str) -> Result<()> {
    let invitation = owner.db.invite(
        p,
        Grant {
            role: Role::Executor,
            device: volunteer.db.identity().device(),
            expires: 0,
            trusted: true,
        },
        600,
    )?;
    volunteer.db.join(&owner.db.identity().id(), &invitation)?;
    Ok(())
}

#[tokio::test]
async fn offers_never_grant_membership_or_host_access() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = node(root.path(), "owner")?;
    let host = node(root.path(), "reader")?;
    let info = owner.control(Control::CreateExample).await?;
    let p = info["project"].as_str().unwrap();
    let q = request(p);
    assert!(host.preview_compute(q.clone()).is_err());
    let invitation = owner.db.invite(
        p,
        Grant {
            role: Role::Contributor,
            device: host.db.identity().device(),
            expires: 0,
            trusted: false,
        },
        600,
    )?;
    host.db.join(&owner.db.identity().id(), &invitation)?;
    sync(&owner, &host, p)?;
    assert!(host.preview_compute(q.clone()).is_err());
    assert!(host.offer_compute(q, "forged").is_err());
    assert!(host.offer_status()?["summary"].is_null());
    assert!(host.settings().projects.is_empty());
    assert!(host.settings().bindings.is_empty());

    // A trusted device still needs an eligible operator to lend a guest.
    // Exercise both preview and confirmation after a signed policy change.
    let other = node(root.path(), "operator")?;
    join(&owner, &other, p)?;
    let me = owner.db.identity().id();
    for exclude in [false, true] {
        owner.db.append(p, Action::Pause { paused: true })?;
        let proposal = || ReviewGroups::Independent {
            groups: if exclude {
                vec![vec![me.clone(), other.db.identity().id()]]
            } else {
                vec![vec![me.clone()]]
            },
            exclude: if exclude { vec![me.clone()] } else { vec![] },
        };
        let preview = owner.review_groups(p, Some(proposal()), None)?;
        let approval = preview["approval"].as_str().unwrap().to_owned();
        owner.review_groups(p, Some(proposal()), Some(approval))?;
        owner.db.append(p, Action::Pause { paused: false })?;
        sync(&owner, &other, p)?;
        for review in [false, true] {
            let q = ComputeRequest {
                review,
                ..request(p)
            };
            for result in [
                other.preview_compute(q.clone()),
                other.offer_compute(q, "stale"),
            ] {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("eligible operator")
                );
            }
        }
        assert!(other.offer_status()?["summary"].is_null());
        assert!(!other.settings().contribution.enabled);
    }
    Ok(())
}

struct Scenario {
    host: Arc<Runtime>,
    first: Arc<Runtime>,
    next: Arc<Runtime>,
    project: Id,
    key: Id,
    _root: tempfile::TempDir,
}

async fn scenario() -> Result<Scenario> {
    scenario_for(Control::CreateExample).await
}

async fn scenario_for(example: Control) -> Result<Scenario> {
    scenario_with_peer(example, None).await
}

async fn scenario_with_peer(example: Control, extra: Option<&Runtime>) -> Result<Scenario> {
    let root = tempfile::tempdir()?;
    let host = node(root.path(), "owner")?;
    let first = node(root.path(), "first")?;
    let next = node(root.path(), "next")?;
    let team = matches!(&example, Control::CreateTeamExample { .. });
    let info = host.control(example).await?;
    let p = info["project"].as_str().unwrap();
    if team {
        assert!(host.db.view(p)?.paused);
        host.db.append(p, Action::Pause { paused: false })?;
    }
    join(&host, &first, p)?;
    join(&host, &next, p)?;
    if let Some(peer) = extra {
        join(&host, peer, p)?;
    }
    let db = &host.db;
    let v = db.view(p)?;
    let author = prompts::agent(
        &local(p, &["implement"]),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Author".into(),
            presentation: "neutral".into(),
            avatar: Default::default(),
        },
    )?;
    db.append(
        p,
        Action::Profile {
            agent: author.clone(),
        },
    )?;
    let goal = info["objective"].as_str().unwrap();
    let title = &v.objectives[goal].title;
    db.append(
        p,
        Action::Plan {
            objective: goal.into(),
            revision: 1,
            tasks: prompts::rule_plan(title, &prompts::rules(title), &v.spec)?,
        },
    )?;
    let task = db.view(p)?.tasks.keys().next().unwrap().clone();
    let change=ChangeSet::create(&host.tree(&v).await?,&task,Proposal{
        summary:"Require open doors and at least one free seat before boarding.".into(),
        edits:vec![Edit{repo:"demo".into(),path:"boarding.py".into(),
            content:"def can_board(train_station, passenger_station, stopped, doors_open, seats_free):\n    return train_station == passenger_station and stopped and doors_open and seats_free > 0\n".into(), remove:false}]
    })?;
    db.append(
        p,
        Action::Claim {
            task,
            agent: author.id(),
            attempt: "change".into(),
            score: 100_000,
            until: now() + 300,
            basis: None,
        },
    )?;
    db.append(
        p,
        Action::Start {
            attempt: "change".into(),
        },
    )?;
    db.append(
        p,
        Action::Submit {
            attempt: "change".into(),
            artifact: db.put(p, &serde_json::to_vec(&change)?)?,
            changes: change.repositories(),
            coauthors: Default::default(),
            usage: Usage::default(),
            rebased_from: None,
        },
    )?;
    let key = db.view(p)?.attempts["change"].result.clone().unwrap();
    for r in [&first, &next] {
        sync(&host, r, p)?;
        let mut a = Assignment::new(v.spec.clone());
        a.replicated_input = true;
        let mut settings = Settings {
            vm: Some(environment(&r.home.join("guests"))?),
            projects: Map::from([(p.into(), a)]),
            ..Default::default()
        };
        // The one-hour offer must override these more permissive device preferences.
        settings.contribution.allow_battery = true;
        settings.contribution.idle_seconds = 0;
        r.configure(settings)?;
    }
    Ok(Scenario {
        host,
        first,
        next,
        project: p.to_owned(),
        key,
        _root: root,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "two trusted peers, a shared snapshot and private guests with Python"]
async fn volunteer_preemption_handoff_and_restart() -> Result<()> {
    let Scenario {
        host,
        first,
        next,
        project,
        key,
        _root,
    } = scenario().await?;
    let p = &project;
    let prior = offer(&first, p)?;
    for sample in [
        reading(0),
        reading(599),
        Health {
            thermal_pending: true,
            ..reading(999)
        },
        Health {
            on_ac: Some(false),
            ..reading(999)
        },
    ] {
        first.pressure(sample);
        first.dispatch()?;
        assert!(first.state.lock().jobs.is_empty());
    }
    first.pressure(reading(600));
    first.dispatch()?;
    tokio::time::timeout(Duration::from_secs(40), async {
        while std::fs::read_dir(first.home.join("guests"))?
            .next()
            .is_none()
        {
            ensure!(
                !first.state.lock().jobs.is_empty(),
                "guest was never dispatched"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let start = std::time::Instant::now();
    first.pressure(reading(0));
    assert!(
        first
            .state
            .lock()
            .jobs
            .values()
            .all(|job| job.token.is_cancelled())
    );
    assert!(start.elapsed() < Duration::from_secs(2));
    tokio::time::timeout(Duration::from_secs(10), async {
        while !first.state.lock().jobs.is_empty()
            || std::fs::read_dir(first.home.join("guests"))?
                .next()
                .is_some()
        {
            first.dispatch()?;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    println!("Temporary guest reclaimed in {:?}", start.elapsed());
    assert!(first.db.view(p)?.candidates[&key].checks.is_empty());
    assert_eq!(first.offer_status()?["summary"]["interrupted"], 1);
    // A single low reading after a load spike must not restart the guest.
    // Only the temporary offer is enabled here.
    first.pressure(Health {
        cpu_pct: 100,
        ..reading(700)
    });
    first.pressure(reading(700));
    assert_eq!(
        first.offer_status()?["blocked"],
        "Waiting for CPU load to settle"
    );
    first.dispatch()?;
    assert!(first.state.lock().jobs.is_empty());
    first.pressure(Health {
        memory_pressure: true,
        ..reading(700)
    });
    first.pressure(reading(700));
    assert_eq!(
        first.offer_status()?["blocked"],
        "Waiting for memory to settle"
    );
    first.dispatch()?;
    assert!(first.state.lock().jobs.is_empty());
    first.end_offer("Owner returned")?;
    assert!(first.offer_compute(request(p), &prior).is_err());
    assert!(!first.settings().projects[p].validation);
    offer(&next, p)?;
    next.pressure(reading(800));
    next.dispatch()?;
    tokio::time::timeout(Duration::from_secs(90), async {
        while !next.state.lock().jobs.is_empty() {
            sample_while_idle(&next, 800);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    let completed = next.db.view(p)?;
    let candidate = &completed.candidates[&key];
    assert_eq!(
        candidate.gate(completed.epoch, &completed.spec),
        Gate::Review,
        "{:?}",
        next.state.lock().feed
    );
    next.verify(&completed, candidate)?;
    assert_eq!(next.offer_status()?["summary"]["checks"], 1);
    assert_eq!(next.offer_status()?["summary"]["reviews"], 0);
    assert!(
        next.offer_status()?["summary"]["transfer_bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    let home = next.home.clone();
    let identity = next.db.identity().clone();
    drop(next);
    let restarted = Runtime::new(Store::open(home.join("data"), identity)?, home, None)?;
    assert_eq!(restarted.offer_status()?["active"], false);
    assert_eq!(restarted.offer_status()?["summary"]["checks"], 1);
    assert!(!restarted.settings().contribution.enabled);
    offer(&first, p)?;
    host.db.revoke(p, &first.db.identity().id())?;
    first.db.update(p, &host.db.charter(p)?)?;
    first.interrupt_obsolete(p);
    assert_eq!(first.offer_status()?["active"], false);
    assert!(first.preview_compute(request(p)).is_err());
    Ok(())
}

fn review_offer(rt: &Runtime, p: &str, replacement: bool) -> Result<Id> {
    let mut s = rt.settings();
    let mut binding = local(p, &["review"]);
    let cores = if replacement { 2 } else { 1 };
    if replacement {
        binding.model = "qwen3-1.7b-q8".into();
        s.vm.as_mut().unwrap().limits.cores = cores;
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.model = binding.model.clone();
            worker.weights = std::env::var("KITHRAIL_PLANNER")?.into();
        }
    }
    let expected = binding.model.clone();
    let id = persistence::profile(&rt.db, p, &binding)?;
    s.bindings.insert(binding.id.clone(), binding);
    rt.configure(s)?;
    let q = ComputeRequest {
        review: true,
        cores,
        ..request(p)
    };
    let preview = rt.preview_compute(q.clone())?;
    assert_eq!(preview["reviewers"]["local"], expected);
    assert!(preview["model_mib"].as_u64().unwrap() > 0);
    rt.offer_compute(q, preview["approval"].as_str().unwrap())?;
    assert_eq!(rt.state.lock().cap_review_threads(4), cores);
    Ok(id)
}

async fn finish_job(rt: &Arc<Runtime>) -> Result<()> {
    rt.pressure(reading(900));
    rt.dispatch()?;
    tokio::time::timeout(Duration::from_secs(450), async {
        while !rt.state.lock().jobs.is_empty() {
            sample_while_idle(rt, 900);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "isolated guests with Python and a verified CPU reviewer"]
async fn return_during_streamed_review_hands_off_without_partial_vote() -> Result<()> {
    let Scenario {
        first,
        next,
        project: p,
        key,
        _root,
        ..
    } = scenario().await?;
    offer(&next, &p)?;
    finish_job(&next).await?;
    assert_eq!(next.offer_status()?["summary"]["checks"], 1);
    next.end_offer("Validation finished")?;
    sync(&next, &first, &p)?;
    let interrupted = review_offer(&first, &p, false)?;
    let active = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = active.clone();
    let probe = tokio::spawn(first.clone().monitor_with(move |_| {
        move || {
            reading(if signal.load(Ordering::Acquire) {
                0
            } else {
                900
            })
        }
    }));
    let pid = tokio::time::timeout(Duration::from_secs(150), async {
        loop {
            first.dispatch()?;
            {
                let state = first.state.lock();
                if let Some((pid, _)) = state.workers.get("local")
                    && state.progress.values().any(|p| p.response_bytes >= 8)
                {
                    return Ok::<_, anyhow::Error>(*pid);
                }
                ensure!(
                    state.feed.iter().all(|e| !e.error),
                    "review interrupted early {:?}",
                    state.feed
                );
                ensure!(
                    first.db.view(&p)?.candidates[&key].reviews.is_empty(),
                    "review did not stream"
                );
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await??;
    let started = std::time::Instant::now();
    active.store(true, Ordering::Release);
    let mut blocked = None;
    loop {
        first.dispatch()?;
        let elapsed = started.elapsed();
        {
            let state = first.state.lock();
            if state.health.idle_secs == Some(0)
                && state.jobs.values().all(|j| j.token.is_cancelled())
            {
                blocked.get_or_insert(elapsed);
            }
        }
        // SAFETY: signal zero only checks the known test process.
        let gone = unsafe { libc::kill(pid as i32, 0) } < 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone
            && blocked.is_some()
            && first.state.lock().jobs.is_empty()
            && std::fs::read_dir(first.home.join("guests"))?
                .next()
                .is_none()
        {
            break;
        }
        ensure!(
            elapsed < Duration::from_secs(10),
            "review did not release resources"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    ensure!(
        blocked.unwrap() < Duration::from_secs(2),
        "review did not pause promptly"
    );
    println!(
        "Stopped review in {:?}, released resources in {:?}",
        blocked.unwrap(),
        started.elapsed()
    );
    let checkpoint = format!("review-checkpoint/{}", digest(&(&p, &interrupted)));
    assert!(
        ReviewHolds::read(&first.db, &p)?
            .get(&key, &interrupted)
            .is_none()
    );
    let saved = first
        .db
        .local::<Value>(&checkpoint)?
        .context("missing private rerun checkpoint")?;
    assert_eq!(saved["proofs"].as_array().unwrap().len(), 1);
    first.dispatch()?;
    assert!(first.state.lock().jobs.is_empty());
    assert!(first.db.view(&p)?.candidates[&key].reviews.is_empty());
    first.end_offer("User resumed work")?;
    assert_eq!(first.state.lock().cap_review_threads(4), 4);
    let receipt = first.offer_status()?["summary"].clone();
    assert_eq!(receipt["reviews"], 0);
    assert_eq!(receipt["interrupted"], 1);
    first.stop.cancel();
    probe.await?;
    sync(&first, &next, &p)?;
    assert!(next.db.local::<Value>(&checkpoint)?.is_none());
    let replacement = review_offer(&next, &p, true)?;
    finish_job(&next).await?;
    let result = next.db.view(&p)?;
    let c = &result.candidates[&key];
    assert_eq!(c.reviews.len(), 1, "{:?}", next.state.lock().feed);
    assert!(c.reviews.contains_key(&replacement));
    assert!(!c.reviews.contains_key(&interrupted));
    next.verify(&result, c)?;
    println!(
        "Replacement independently completed review, approved = {}",
        c.reviews[&replacement].approve
    );
    let receipt = next.offer_status()?["summary"].clone();
    assert_eq!(receipt["reviews"], 1);
    assert!(receipt["transfer_bytes"].as_u64().unwrap() > 0);
    next.end_offer("Completed review")?;
    Ok(())
}

struct ReviewProbe {
    binding: Binding,
    problem: prompts::ReviewProblem,
    calls: AtomicU64,
    guided: AtomicU64,
    pause_on_retry: std::sync::atomic::AtomicBool,
    grounded: bool,
}

#[async_trait]
impl Provider for ReviewProbe {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(
        &self,
        p: &Prompt,
        cancel: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ensure!(
            p.prompt.contains("boarding.py"),
            "expected a blind code review"
        );
        if p.system.contains(self.problem.guidance()) {
            self.guided.fetch_add(1, Ordering::SeqCst);
            if self.pause_on_retry.load(Ordering::SeqCst) {
                cancel.cancel();
                bail!("interrupted before the retry returned");
            }
        }
        let text = if self.grounded {
            json!({"verdict":"approve","source_line":1,"evidence":
                "The return expression now checks for an open door and available capacity before letting a waiting passenger board a stopped train at that station."})
        } else if self.problem == prompts::ReviewProblem::Format {
            // Real adapters report usage even when the completed response
            // subsequently fails their structured-output check.
            stream(Update::Usage {
                input: 44,
                output: 42,
            });
            return Err(kithrail_providers::InvalidOutput.into());
        } else {
            json!({"verdict":"approve","source_line":0,"evidence":"looks good"})
        };
        Ok(Completion {
            text: text.to_string(),
            input: 44,
            output: 42,
            millis: 30,
            peak_mib: 0,
        })
    }
}

fn probe(rt: &Runtime, name: &str, grounded: bool) -> Arc<ReviewProbe> {
    probe_for(rt, name, grounded, prompts::ReviewProblem::Length)
}

fn probe_for(
    rt: &Runtime,
    name: &str,
    grounded: bool,
    problem: prompts::ReviewProblem,
) -> Arc<ReviewProbe> {
    let provider = Arc::new(ReviewProbe {
        binding: rt.settings().bindings[name].clone(),
        problem,
        calls: AtomicU64::new(0),
        guided: AtomicU64::new(0),
        pause_on_retry: std::sync::atomic::AtomicBool::new(false),
        grounded,
    });
    rt.state
        .lock()
        .adapters
        .insert(name.into(), provider.clone());
    provider
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "private guests, two local bindings and scripted interruptions while generating a blind review"]
async fn two_load_interruptions_rotate_only_the_eligible_local_review() -> Result<()> {
    let Scenario {
        first,
        next,
        project: p,
        key,
        _root,
        ..
    } = scenario().await?;
    offer(&next, &p)?;
    finish_job(&next).await?;
    next.end_offer("Validated")?;
    sync(&next, &first, &p)?;
    let mut settings = first.settings();
    let small = local(&p, &["review"]);
    let mut large = small.clone();
    large.id = "second".into();
    large.model = "qwen3-1.7b-q8".into();
    if let Endpoint::Local { worker } = &mut large.endpoint {
        worker.model = large.model.clone();
        worker.weights = std::env::var("KITHRAIL_PLANNER")?.into();
    }
    let interrupted = persistence::profile(&first.db, &p, &large)?;
    let replacement = persistence::profile(&first.db, &p, &small)?;
    settings.bindings.insert(large.id.clone(), large.clone());
    settings.bindings.insert(small.id.clone(), small);
    first.configure(settings)?;
    first.pressure(reading(900));
    let request = ComputeRequest {
        review: true,
        ..request(&p)
    };
    let preview = first.preview_compute(request.clone())?;
    first.offer_compute(request, preview["approval"].as_str().unwrap())?;
    let ready = probe(&first, "local", true);
    first
        .state
        .lock()
        .adapters
        .insert(large.id.clone(), Arc::new(PendingUse(large)));
    for iteration in 0..2 {
        first.dispatch()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            loop {
                {
                    let s = first.state.lock();
                    let job = s.jobs.values().next().context("missing initial review")?;
                    ensure!(
                        job.agent.as_ref() == Some(&interrupted),
                        "unexpected initial reviewer"
                    );
                    if s.progress.get(&job.key).is_some_and(|p| p.phase.is_some()) {
                        break;
                    }
                }
                sample_while_idle(&first, 900);
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        let busy = if iteration == 0 {
            Health {
                cpu_pct: 99,
                ..reading(900)
            }
        } else {
            Health {
                gpu_pct: Some(99),
                ..reading(900)
            }
        };
        first.pressure(busy);
        tokio::time::timeout(Duration::from_secs(10), async {
            while !first.state.lock().jobs.is_empty() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await?;
        // A missing GPU sample after a load spike keeps the gate closed.
        // Supply a real low reading at both ends of the quiet interval.
        let quiet = Health {
            gpu_pct: Some(0),
            ..reading(900)
        };
        first.pressure(quiet.clone());
        first.dispatch()?;
        assert!(first.state.lock().jobs.is_empty(), "cooldown was bypassed");
        assert!(first.db.view(&p)?.candidates[&key].reviews.is_empty());
        assert_eq!(ready.calls.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_secs(16)).await;
        first.pressure(quiet);
    }
    finish_job(&first).await?;
    let v = first.db.view(&p)?;
    let votes = &v.candidates[&key].reviews;
    assert_eq!(votes.len(), 1, "{:?}", first.state.lock().feed);
    assert!(votes[&replacement].approve);
    assert!(!votes[&replacement].reruns.is_empty());
    assert!(!votes.contains_key(&interrupted));
    assert_eq!(ready.calls.load(Ordering::SeqCst), 1);
    assert!(first.db.allowances()?.is_empty());
    assert_eq!(first.offer_status()?["summary"]["reviews"], 1);
    first.end_offer("Finished")?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "private Linux reruns, a local binding and a scripted interrupted review"]
async fn restart_after_a_rejected_answer_keeps_only_one_guided_retry() -> Result<()> {
    use prompts::ReviewProblem::{Format, Length};
    for (problem, corrected) in [(Length, false), (Format, false), (Format, true)] {
        resume_review_after_rejection(problem, corrected).await?;
    }
    included::review_after_interruption().await?;
    included::shared_last_call().await?;
    Ok(())
}

async fn resume_review_after_rejection(
    problem: prompts::ReviewProblem,
    corrected: bool,
) -> Result<()> {
    let Scenario {
        first,
        next,
        project: p,
        key,
        _root,
        ..
    } = scenario().await?;
    offer(&next, &p)?;
    finish_job(&next).await?;
    next.end_offer("Validated")?;
    sync(&next, &first, &p)?;
    let agent = review_offer(&first, &p, false)?;
    let initial = probe_for(&first, "local", false, problem);
    initial.pause_on_retry.store(true, Ordering::SeqCst);
    finish_job(&first).await?;
    assert_eq!(initial.calls.load(Ordering::SeqCst), 2);
    assert_eq!(initial.guided.load(Ordering::SeqCst), 1);
    assert!(first.db.view(&p)?.candidates[&key].reviews.is_empty());
    assert!(
        ReviewHolds::read(&first.db, &p)?
            .get(&key, &agent)
            .is_none()
    );
    first.end_offer("Restarting")?;
    let who = first.db.identity().clone();
    let home = first.home.clone();
    drop(first);
    let rt = Runtime::new(Store::open(home.join("data"), who)?, home, None)?;
    rt.pressure(reading(900));
    let req = ComputeRequest {
        review: true,
        ..request(&p)
    };
    let preview = rt.preview_compute(req.clone())?;
    rt.offer_compute(req, preview["approval"].as_str().unwrap())?;
    let resumed = probe_for(&rt, "local", corrected, problem);
    finish_job(&rt).await?;
    assert_eq!(
        resumed.calls.load(Ordering::SeqCst),
        1,
        "{:?}",
        rt.state.lock().feed
    );
    assert_eq!(resumed.guided.load(Ordering::SeqCst), 1);
    let holds = ReviewHolds::read(&rt.db, &p)?;
    let view = rt.db.view(&p)?;
    let candidate = &view.candidates[&key];
    if corrected {
        assert!(holds.get(&key, &agent).is_none());
        assert_eq!(candidate.reviews.len(), 1);
        assert!(candidate.reviews[&agent].approve);
        assert!(!candidate.reviews[&agent].reruns.is_empty());
        rt.verify(&view, candidate)?;
    } else {
        let token = holds.get(&key, &agent).context("expected a local hold")?;
        assert!(holds.explanation(token).contains(&problem.to_string()));
        assert!(candidate.reviews.is_empty());
    }
    if problem == prompts::ReviewProblem::Format {
        let usage = rt
            .db
            .generation_stats(&p)?
            .into_iter()
            .find(|s| s.agent == agent && s.activity == Operation::REVIEWING)
            .context("missing review usage")?;
        assert_eq!(
            (usage.calls, usage.interruptions, usage.unreported),
            (3, 1, 1)
        );
        assert_eq!((usage.input, usage.output), (88, 84));
        assert_eq!(usage.failures, if corrected { 1 } else { 2 });
        assert!(rt.db.allowances()?.is_empty());
    }
    assert!(ReviewHolds::read(&next.db, &p)?.get(&key, &agent).is_none());
    rt.end_offer("Finished")?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "private Linux checks, two approved local model bindings and scripted review replies"]
async fn missing_evidence_yields_to_another_model_even_after_restart() -> Result<()> {
    yield_to_replacement(false).await?;
    yield_to_replacement(true).await
}

fn offer_reviewers(rt: &Runtime, p: &str) -> Result<()> {
    rt.pressure(reading(900));
    let req = ComputeRequest {
        review: true,
        ..request(p)
    };
    let preview = rt.preview_compute(req.clone())?;
    rt.offer_compute(req, preview["approval"].as_str().unwrap())?;
    Ok(())
}

async fn yield_to_replacement(capacity: bool) -> Result<()> {
    let Scenario {
        first,
        next,
        project: p,
        key,
        _root,
        ..
    } = scenario().await?;
    offer(&next, &p)?;
    finish_job(&next).await?;
    next.end_offer("Validated")?;
    sync(&next, &first, &p)?;
    let agent = if capacity {
        // This binding can review 384 bytes per turn. The ordinary boarding
        // patch fits two such sections, but only one turn is authorized.
        let mut settings = first.settings();
        settings.max_generations = 1;
        let mut small = local(&p, &["review"]);
        small.context = 2816;
        let agent = persistence::profile(&first.db, &p, &small)?;
        settings.bindings.insert(small.id.clone(), small);
        first.configure(settings)?;
        offer_reviewers(&first, &p)?;
        agent
    } else {
        review_offer(&first, &p, false)?
    };
    let weak = probe(&first, "local", false);
    finish_job(&first).await?;
    let token = |rt: &Runtime| -> Result<Id> {
        let queue = &rt.dashboard(Some(&p))?["review_queue"][&key];
        assert_eq!(queue["eligible"], 0, "{queue}");
        let reason = queue["local"][0]["reason"]
            .as_str()
            .context("missing local reason")?;
        if capacity {
            assert!(reason.contains("context"), "{reason}");
            assert!(reason.contains("another reviewer"), "{reason}");
            assert!(rt.db.allowances()?.is_empty());
            assert!(rt.db.generation_stats(&p)?.iter().all(|s| s.calls == 0));
        } else {
            assert!(reason.contains("length limit"), "{reason}");
        }
        assert!(!reason.contains("looks good"));
        Ok(queue["local"][0]["hold"]
            .as_str()
            .context("missing local hold")?
            .to_string())
    };
    let calls = if capacity { 0 } else { 2 };
    assert_eq!(
        weak.calls.load(Ordering::SeqCst),
        calls,
        "{:?}",
        first.state.lock().feed
    );
    let hold = token(&first)?;
    let retry = |expected: &str| Control::RetryReview {
        project: p.clone(),
        candidate: key.clone(),
        agent: agent.clone(),
        expected: expected.into(),
    };
    assert!(first.control(retry("unrelated")).await.is_err());
    first.control(retry(&hold)).await?;
    finish_job(&first).await?;
    let again = token(&first)?;
    assert_ne!(hold, again);
    assert!(first.control(retry(&hold)).await.is_err());
    assert_eq!(weak.calls.load(Ordering::SeqCst), 2 * calls);
    assert!(first.db.view(&p)?.candidates[&key].reviews.is_empty());
    first.end_offer("Restarting")?;
    let who = first.db.identity().clone();
    let home = first.home.clone();
    drop(first);
    let rt = Runtime::new(Store::open(home.join("data"), who)?, home, None)?;
    assert_eq!(token(&rt)?, again);
    if capacity {
        assert_eq!(rt.settings().max_generations, 1);
        offer_reviewers(&rt, &p)?;
        let reconnected = probe(&rt, "local", false);
        finish_job(&rt).await?;
        assert_eq!(reconnected.calls.load(Ordering::SeqCst), 0);
        assert_eq!(token(&rt)?, again);
        assert!(rt.db.view(&p)?.candidates[&key].reviews.is_empty());
        rt.end_offer("Waiting for another reviewer")?;
    }
    let mut settings = rt.settings();
    let mut b = settings.bindings["local"].clone();
    b.id = "second".into();
    b.model = "qwen3-1.7b-q8".into();
    b.context = 8192;
    if let Endpoint::Local { worker } = &mut b.endpoint {
        worker.model = b.model.clone();
        worker.weights = std::env::var("KITHRAIL_PLANNER")?.into();
    }
    let second = persistence::profile(&rt.db, &p, &b)?;
    settings.bindings.insert(b.id.clone(), b);
    rt.configure(settings)?;
    offer_reviewers(&rt, &p)?;
    let held = probe(&rt, "local", false);
    let good = probe(&rt, "second", true);
    finish_job(&rt).await?;
    let v = rt.db.view(&p)?;
    let candidate = &v.candidates[&key];
    assert_eq!(held.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        good.calls.load(Ordering::SeqCst),
        1,
        "{:?}",
        rt.state.lock().feed
    );
    assert_eq!(candidate.reviews.len(), 1);
    assert!(candidate.reviews[&second].approve);
    assert!(!candidate.reviews[&second].reruns.is_empty());
    assert!(!candidate.reviews.contains_key(&agent));
    rt.verify(&v, candidate)?;
    sync(&rt, &next, &p)?;
    assert!(ReviewHolds::read(&next.db, &p)?.get(&key, &agent).is_none());
    rt.end_offer("Finished")?;
    if capacity {
        // Permit the smaller reviewer to read the complete change across
        // two sections. Only its own newly completed review may add a vote.
        rt.control(retry(&again)).await?;
        let mut settings = rt.settings();
        settings.max_generations = 2;
        rt.configure(settings)?;
        offer_reviewers(&rt, &p)?;
        let restored = probe(&rt, "local", true);
        finish_job(&rt).await?;
        assert_eq!(restored.calls.load(Ordering::SeqCst), 2);
        let v = rt.db.view(&p)?;
        let candidate = &v.candidates[&key];
        assert_eq!(candidate.reviews.len(), 2);
        let review = &candidate.reviews[&agent];
        assert!(review.approve && !review.reruns.is_empty());
        assert!(review.evidence.contains("Section 1 of 2"));
        assert!(review.evidence.contains("Section 2 of 2"));
        assert!(rt.db.allowances()?.is_empty());
        rt.verify(&v, candidate)?;
        rt.end_offer("Finished")?;
    }
    Ok(())
}
