//! An incoming vote between a format error and the next call can cancel a
//! retry without losing the first call's receipt. All providers are scripted.
use super::*;
use crate::prompts::ReviewProblem;
use crate::review_holds::ReviewFormatReceipt;

#[derive(Clone, Copy, PartialEq)]
enum Arrival {
    OtherApproval,
    OtherBlocker,
    OwnApproval,
    Retired,
    LastCall,
}

#[tokio::test]
async fn format_retry_waits_for_room_to_finish_the_remaining_sections() -> Result<()> {
    retry_after(Arrival::LastCall).await
}

#[tokio::test]
async fn current_review_can_retry() -> Result<()> {
    retry_after(Arrival::OtherApproval).await
}

#[tokio::test]
async fn closed_review_cancels_before_retry() -> Result<()> {
    retry_after(Arrival::OtherBlocker).await
}

#[tokio::test]
async fn already_voted_reviewer_cancels_before_retry() -> Result<()> {
    retry_after(Arrival::OwnApproval).await
}

#[tokio::test]
async fn retired_reviewer_cancels_before_retry() -> Result<()> {
    retry_after(Arrival::Retired).await
}

fn check_review_capacity(rt: &Runtime, job: &Job, key: &str, account: &str) -> Result<()> {
    let queue = |expected: usize| -> Result<Value> {
        let status = rt.dashboard_focused(Some(&job.project), Some(key))?;
        let q = &status["review_queue"][key];
        assert_eq!(q["remaining"], 2, "{q}");
        assert_eq!(q["eligible"], expected, "{q}");
        assert_eq!(q["local"].as_array().unwrap().len(), 1);
        let recap = rt.recap(Some(&job.project), true, None, None)?;
        let item = recap["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["candidate"] == key)
            .context("review missing from recap")?;
        assert_eq!(item["review"]["eligible"], expected, "{item}");
        Ok(q["local"][0]["reason"].clone())
    };
    let db = &rt.db;
    let before = db.allowance(account)?;
    queue(1)?;
    // The exercise is directed. Its review can still use the reserve
    // once the ordinary allowance is fully committed elsewhere.
    let ordinary = id();
    let held = db.reserve(
        account,
        ordinary.clone(),
        before.available(now(), false),
        false,
    )?;
    assert_eq!(held.available(now(), false).units, 0);
    assert!(held.available(now(), true).units > 0);
    let project = db.view(&job.project)?;
    let adapter = job.provider.as_ref().unwrap().binding();
    let settings = rt.settings();
    let capacity = |urgent| {
        workflow::capacity(
            db,
            &project,
            &settings,
            &Health::default(),
            adapter,
            urgent,
            false,
        )
    };
    assert!(capacity(false).funding.is_none());
    assert!(capacity(true).funding.is_some());
    queue(1)?;
    assert_eq!(db.allowance(account)?, held);
    db.settle(account, &ordinary, &Exposure::default())?;
    // A delayed binding cannot replace a missing vote. The same applies
    // to a retry for just this candidate, but not to a running review.
    let binding = format!("provider/{}", job.binding_id().unwrap());
    let until = now() + 90;
    rt.state.lock().retry.insert(binding.clone(), until);
    queue(0)?;
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    assert_eq!(queue(1)?, "Reviewing in a private guest");
    rt.state.lock().jobs.remove(&job.key);
    rt.state.lock().retry.insert(job.key.clone(), until + 60);
    rt.state.lock().retry.insert(binding, 0);
    queue(0)?;
    rt.state.lock().retry.insert(job.key.clone(), 0);
    queue(1)?;
    // The account can fund another call, but not a duplicate of this review.
    let token = id();
    let one = Exposure {
        units: 1,
        micros: 0,
    };
    let held = db.reserve_for(account, token.clone(), one, true, job.included_scope())?;
    assert!(held.available(now(), false).units > 0);
    assert_eq!(
        queue(0)?,
        "Reconcile the previous subscription call for this review"
    );
    assert_eq!(db.allowance(account)?, held);

    // Reserve all other capacity. The active job still occupies a seat.
    let rest = id();
    let last = db.reserve(account, rest.clone(), held.available(now(), true), true)?;
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    assert_eq!(queue(1)?, "Reviewing in a private guest");
    assert_eq!(db.allowance(account)?, last);
    rt.state.lock().jobs.remove(&job.key);
    db.settle(account, &token, &Exposure::default())?;
    // A different request can also consume the last available call.
    let other = id();
    let free = db.allowance(account)?.available(now(), true);
    db.reserve(account, other.clone(), free, true)?;
    queue(0)?;
    db.settle(account, &other, &Exposure::default())?;
    db.settle(account, &rest, &Exposure::default())?;
    queue(1)?;
    assert_eq!(db.allowance(account)?, before);
    Ok(())
}

async fn retry_after(arrival: Arrival) -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = node(root.path(), "owner")?;
    let rt = node(root.path(), "reviewer")?;
    let other = node(root.path(), "peer")?;
    let info = owner
        .control(Control::CreateTeamExample {
            providers: ["codex".to_owned()].into(),
        })
        .await?;
    let p = info["project"].as_str().unwrap();
    let db = &owner.db;
    db.append(p, Action::Pause { paused: false })?;
    join(&owner, &rt, p)?;
    join(&owner, &other, p)?;
    assert!(db.charter(p)?.current().public_reviews.is_none());
    let author = persistence::profile(db, p, &local(p, &["implement"]))?;
    let task = persistence::plan(db, p, info["objective"].as_str().unwrap(), false)?;
    let tree = owner.tree(&db.view(p)?).await?;
    let change = ChangeSet::create(
        &tree,
        &task,
        Proposal {
            summary: "Check doors and remaining seats.".into(),
            edits: vec![Edit {
                repo: "demo".into(),
                path: "boarding.py".into(),
                content: concat!(
                    "def can_board(train_station, passenger_station, stopped, doors_open, seats_free):\n",
                    "    return train_station == passenger_station and stopped and doors_open and seats_free > 0\n"
                )
                .into(),
                remove: false,
            }],
        },
    )?;
    let artifact = db.put(p, &serde_json::to_vec(&change)?)?;
    persistence::start_attempt(db, p, &task, &author, "change")?;
    db.append(
        p,
        Action::Submit {
            attempt: "change".into(),
            artifact: artifact.clone(),
            changes: change.repositories(),
            coauthors: Default::default(),
            usage: Usage::default(),
            rebased_from: None,
        },
    )?;
    let view = db.view(p)?;
    let key = view.attempts["change"].result.clone().unwrap();
    db.append(
        p,
        Action::Validate {
            candidate: key.clone(),
            checks: vec![persistence::test_report(db, &view, &artifact, "OK", None)?],
        },
    )?;
    sync(&owner, &rt, p)?;
    sync(&owner, &other, p)?;

    let db = &rt.db;
    let binding = coverage::included(p, "initial", &["review"]);
    let account = binding.payment.account().unwrap();
    db.configure_allowance(
        account,
        Allowance {
            capacity: if arrival == Arrival::LastCall { 2 } else { 12 },
            ..Default::default()
        },
    )?;
    let agent = persistence::profile(db, p, &binding)?;
    let mut assignment = Assignment::new(view.spec.clone());
    assignment.replicated_input = true;
    rt.configure(Settings {
        projects: Map::from([(p.into(), assignment)]),
        bindings: Map::from([(binding.id.clone(), binding.clone())]),
        contribution: enabled(),
        ..Default::default()
    })?;
    let adapter = script(&rt, &binding, Reply::CorrectFormat);
    let job = Job {
        key: format!("{p}/review/{key}/{agent}"),
        project: p.into(),
        task: Some(task.clone()),
        agent: Some(agent.clone()),
        spec: digest(&view.spec),
        epoch: view.epoch,
        start: now(),
        op: Operation::Review {
            candidate: key.clone(),
        },
        token: CancellationToken::new(),
        provider: Some(adapter.clone()),
    };
    let view = db.view(p)?;
    rt.verify(&view, &view.candidates[&key])?;
    if arrival == Arrival::OtherApproval {
        check_review_capacity(&rt, &job, &key, account)?;
    }
    let sections = change.review_parts(&tree, 2048, 2).await?;
    assert_eq!(sections.len(), 1);
    let data = json!({
        "task": view.tasks[&task].work.title,
        "criteria": view.tasks[&task].work.criteria,
        "change": sections[0],
        "reproduction": [{"check":"boarding", "passed":true, "output":"OK"}]
    });
    let mut request = prompts::review_code(&data, 384)?;
    // Use a fixed test reading. A monitor timeout must not explain a refusal.
    rt.state.lock().health = reading(900);
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    let error = rt.generate(&job, &request.prompt, true).await.unwrap_err();
    assert!(error.is::<kithrail_providers::InvalidOutput>());
    let receipt = error.downcast_ref::<ReviewFormatReceipt>().unwrap().clone();
    let mut retry = ReviewHolds::read(db, p)?.second_attempts(&key, &agent, &sections);
    retry.remember(0, ReviewProblem::Format);
    rt.record_review_problem(
        &job,
        &key,
        ReviewProblem::Format,
        Some(&retry),
        Some(receipt.clone()),
    )?;
    let held = db.allowance(account)?;
    assert_eq!(held.outstanding.len(), 1);
    assert_eq!(
        held.outstanding[&receipt.0],
        Exposure {
            units: 1,
            micros: 0
        }
    );
    assert!(held.pending_work.is_empty());
    let history = db.billing_history(account, None)?;
    assert_eq!(history[0]["action"], "review-format");
    assert_eq!(history[0]["details"]["reservation"], receipt.0);
    assert_eq!(
        ReviewHolds::read(db, p)?
            .second_attempts(&key, &agent, &sections)
            .previous(0),
        Some(ReviewProblem::Format)
    );
    let usage = db.account_usage(account)?.tokens;
    assert_eq!((usage.calls, usage.input, usage.output), (1, 30, 9));
    let stats = json!(db.generation_stats(p)?);
    if arrival == Arrival::LastCall {
        // The first malformed reply is still held. A format retry would
        // consume the second and last available call before section two.
        assert_eq!(held.available(now(), true).units, 1);
        let plan = CallPlan {
            urgent: true,
            minimum: 2,
        };
        let result = rt
            .generate_checked(&job, &request.prompt, plan, &[], None, Ok)
            .await;
        assert!(result.is_err() && job.token.is_cancelled());
        assert_eq!(adapter.calls.load(Ordering::SeqCst), 1);
        assert_eq!(db.allowance(account)?, held);
        assert_eq!(db.billing_history(account, None)?, history);
        assert_eq!(db.account_usage(account)?.tokens, usage);
        assert_eq!(json!(db.generation_stats(p)?), stats);
        assert!(db.view(p)?.candidates[&key].reviews.is_empty());
        return Ok(());
    }

    // Store the signed vote before notifying the runtime. The raw sync helper
    // replicates records and proof objects without calling interrupt_obsolete.
    let (voter, reviewer) = if arrival == Arrival::OwnApproval {
        (&rt, agent.clone())
    } else {
        (&other, persistence::profile(&other.db, p, &binding)?)
    };
    let blocking = arrival == Arrival::OtherBlocker;
    let proof = persistence::test_report(&voter.db, &view, &artifact, "OK", Some(&reviewer))?;
    voter.db.append(
        p,
        Action::Review {
            candidate: key.clone(),
            reviewer: reviewer.clone(),
            approve: !blocking,
            blocking,
            evidence: if blocking {
                "The seat check can raise a type error when availability has not loaded."
            } else {
                "An open door alone cannot admit a passenger when no seats remain."
            }
            .into(),
            suggestion: None,
            reruns: vec![proof],
        },
    )?;
    if arrival != Arrival::OwnApproval {
        sync(&other, &rt, p)?;
    }
    if arrival == Arrival::Retired {
        db.append(
            p,
            Action::RetireAgent {
                agent: agent.clone(),
            },
        )?;
    }
    let latest = db.view(p)?;
    assert_eq!(
        latest.retired_agents.contains_key(&agent),
        arrival == Arrival::Retired
    );
    let candidate = &latest.candidates[&key];
    assert_eq!(candidate.reviews.len(), 1);
    assert!(candidate.reviews.contains_key(&reviewer));
    assert_eq!(
        candidate.gate(latest.epoch, &latest.spec),
        if blocking {
            Gate::Rejected
        } else {
            Gate::Review
        }
    );
    assert_eq!(
        candidate.reviews.contains_key(&agent),
        arrival == Arrival::OwnApproval
    );
    assert!(rt.state.lock().fresh_reading(now()));
    assert!(!job.token.is_cancelled());
    request.prompt.system.push(' ');
    request
        .prompt
        .system
        .push_str(ReviewProblem::Format.guidance());
    let result = rt.generate(&job, &request.prompt, true).await;
    if arrival == Arrival::OtherApproval {
        request.assess(&result?.text, &view.tasks[&task].work, &change.summary)?;
        assert!(!job.token.is_cancelled());
        assert_eq!(adapter.calls.load(Ordering::SeqCst), 2);
        assert_eq!(adapter.reviewer.guided.load(Ordering::SeqCst), 1);
        let after = db.allowance(account)?;
        assert_eq!(after.outstanding, held.outstanding);
        assert_eq!(after.spent, held.spent + 1);
        let totals = db.account_usage(account)?.tokens;
        assert_eq!((totals.calls, totals.input, totals.output), (2, 74, 51));
    } else {
        assert_eq!(
            adapter.calls.load(Ordering::SeqCst),
            1,
            "stale review reached provider"
        );
        assert!(result.is_err() && job.token.is_cancelled());
        assert_eq!(rt.state.lock().progress[&job.key].turns, 1);
        assert_eq!(db.allowance(account)?, held);
        assert_eq!(db.billing_history(account, None)?, history);
        assert_eq!(db.account_usage(account)?.tokens, usage);
        assert_eq!(json!(db.generation_stats(p)?), stats);
    }
    Ok(())
}
