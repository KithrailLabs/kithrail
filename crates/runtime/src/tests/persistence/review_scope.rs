//! A historical candidate can retain a passing validation and an open vote
//! gate even though its task can no longer receive a review.
use super::*;

enum Change {
    Steered,
    Cancelled,
    Retired,
    Voted,
}

#[test]
fn fleet_review_time_comes_only_from_a_signed_local_vote() -> Result<()> {
    for approve in [true, false] {
        let dir = tempfile::tempdir()?;
        let (db, p, task, author) = fixture(dir.path(), false)?;
        let candidate = submit_boarding(&db, &p, &task, &author)?;
        let mut binding = local(&p, &["review"]);
        binding.model = "qwen3-1.7b-q8".into();
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.model.clone_from(&binding.model);
        }
        let reviewer = profile(&db, &p, &binding)?;
        let view = db.view(&p)?;
        let artifact = &view.candidates[&candidate].artifact;
        let check = test_report(&db, &view, artifact, "110", None)?;
        let rerun = test_report(&db, &view, artifact, "110", Some(&reviewer))?;
        db.append(
            &p,
            Action::Validate {
                candidate: candidate.clone(),
                checks: vec![check],
            },
        )?;
        let vote = db.append(
            &p,
            Action::Review {
                candidate,
                reviewer: reviewer.clone(),
                approve,
                blocking: !approve,
                evidence: "The independent run measured 110, below the required ceiling of 120."
                    .into(),
                suggestion: None,
                reruns: vec![rerun],
            },
        )?;
        let at = vote.value.time;
        let node = db.identity().id();
        let hash = vote.hash();
        let mut after = db.view(&p)?;
        let review = crate::fleet::local_review;
        assert_eq!(
            review(&after, &node, &vote, &hash, at),
            Some(reviewer.as_str())
        );
        assert!(review(&view, &node, &vote, &hash, at).is_none());
        assert!(review(&after, &author, &vote, &hash, at).is_none());
        assert!(review(&after, &node, &vote, &hash, at - 1).is_none());
        let mut changed = vote.clone();
        changed.value.time -= 1;
        assert!(review(&after, &node, &changed, &changed.hash(), at).is_none());
        after.conflicts.insert(hash.clone(), "Rejected".into());
        assert!(review(&after, &node, &vote, &hash, at).is_none());

        // No wallet, network or provider is involved. Only the internal
        // projection sees the index, even after reloading the signed vote.
        db.rebuild(&p)?;
        let rt = Runtime::new(db, dir.path().into(), None)?;
        rt.state.lock().settings = Settings {
            projects: Map::from([(p.clone(), Assignment::new(view.spec))]),
            bindings: Map::from([(binding.id.clone(), binding)]),
            contribution: enabled(),
            ..Default::default()
        };
        assert!(rt.dashboard(Some(&p))?.get("fleet_review_times").is_none());
        let private = rt.fleet_dashboard(Some(&p))?;
        assert_eq!(private["fleet_review_times"], json!({(reviewer):at}));
        let rows =
            kithrail_fleet::projection::project(&[private], now()).map_err(anyhow::Error::msg)?;
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.updated_at, Some(at));
        assert!(matches!(
            row.state,
            kithrail_fleet::Phase::Idle | kithrail_fleet::Phase::Blocked
        ));
        assert!(row.project.is_none() && row.done.is_none() && row.total.is_none());
    }
    Ok(())
}

#[tokio::test]
async fn superseded_review_keeps_history_but_cannot_be_retried() -> Result<()> {
    check_retry(Change::Steered).await?;
    check_retry(Change::Cancelled).await
}

#[tokio::test]
async fn another_reviewers_open_seat_does_not_authorize_retry() -> Result<()> {
    check_retry(Change::Voted).await?;
    check_retry(Change::Retired).await
}

async fn check_retry(change: Change) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (db, p, task, author) = fixture(dir.path(), false)?;
    let candidate = submit_boarding(&db, &p, &task, &author)?;
    let mut binding = local(&p, &["review"]);
    binding.model = "qwen3-1.7b-q8".into();
    if let Endpoint::Local { worker } = &mut binding.endpoint {
        worker.model.clone_from(&binding.model);
    }
    let agent = profile(&db, &p, &binding)?;
    let v = db.view(&p)?;
    let check = test_report(&db, &v, &v.candidates[&candidate].artifact, "110", None)?;
    db.append(
        &p,
        Action::Validate {
            candidate: candidate.clone(),
            checks: vec![check],
        },
    )?;
    let rt = Runtime::new(db, dir.path().into(), None)?;
    rt.state.lock().settings = Settings {
        projects: Map::from([(p.clone(), Assignment::new(v.spec))]),
        bindings: Map::from([(binding.id.clone(), binding)]),
        ..Default::default()
    };
    // Seed the same encrypted local record read after a restart. No agent
    // call, test VM or operating allowance is needed to release a live hold.
    let hold = |token: &str| {
        rt.db.set_local(
            &format!("review-holds/v1/{p}"),
            &Map::from([(candidate.clone(), Map::from([(agent.clone(), token)]))]),
        )
    };
    let retry = |token: &str| Control::RetryReview {
        project: p.clone(),
        candidate: candidate.clone(),
        agent: agent.clone(),
        expected: token.into(),
    };
    let status = || Control::Status {
        project: Some(p.clone()),
        focus: Some(candidate.clone()),
    };
    hold("first")?;
    rt.control(retry("first")).await?;
    hold("second")?;
    let before = rt.control(status()).await?;
    assert_eq!(before["states"][&task], "review");
    assert_eq!(
        before["review_queue"][&candidate]["local"][0]["hold"],
        "second"
    );

    let expected = match change {
        Change::Steered => {
            rt.control(Control::Steer {
                project: p.clone(),
                objective: "goal".into(),
                revision: 1,
                title: "Keep both destination names in the route description.".into(),
                goal: None,
            })
            .await?;
            "superseded"
        }
        Change::Cancelled => {
            rt.db.append(
                &p,
                Action::Cancel {
                    task: task.clone(),
                    round: 0,
                },
            )?;
            "cancelled"
        }
        Change::Retired => {
            rt.db.append(
                &p,
                Action::RetireAgent {
                    agent: agent.clone(),
                },
            )?;
            "review"
        }
        Change::Voted => {
            let v = rt.db.view(&p)?;
            let rerun = test_report(
                &rt.db,
                &v,
                &v.candidates[&candidate].artifact,
                "110",
                Some(&agent),
            )?;
            rt.db.append(
                &p,
                Action::Review {
                    candidate: candidate.clone(),
                    reviewer: agent.clone(),
                    approve: true,
                    blocking: false,
                    evidence:
                        "The independent run measured 110, below the required ceiling of 120."
                            .into(),
                    suggestion: None,
                    reruns: vec![rerun],
                },
            )?;
            "review"
        }
    };
    let after = rt.control(status()).await?;
    assert_eq!(after["states"][&task], expected);
    assert_eq!(after["gates"][&candidate], "review");
    let released = rt.control(retry("second")).await.is_ok();
    let queue = &after["review_queue"][&candidate];
    if expected == "review" {
        assert_eq!(queue["local"], json!([]));
        assert!(!released);
    } else {
        assert_eq!(
            after["view"]["candidates"][&candidate],
            before["view"]["candidates"][&candidate]
        );
        assert_eq!((queue.is_object(), released), (false, false));
    }
    assert_eq!(
        ReviewHolds::read(&rt.db, &p)?
            .get(&candidate, &agent)
            .map(String::as_str),
        Some("second")
    );
    Ok(())
}

#[test]
fn validation_queue_tracks_the_active_task_round() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (db, p, task, author) = fixture(dir.path(), false)?;
    let candidate = submit_boarding(&db, &p, &task, &author)?;
    let rt = Runtime::new(db, dir.path().into(), None)?;
    let status = || rt.dashboard_focused(Some(&p), Some(&candidate));
    assert!(status()?["validation_queue"][&candidate].is_object());
    let question = "Which stations should be included?";
    rt.db.append(
        &p,
        Action::Question {
            task: task.clone(),
            round: 0,
            text: question.into(),
        },
    )?;
    let waiting = status()?;
    assert_eq!(waiting["states"][&task], "blocked");
    assert!(waiting["validation_queue"][&candidate].is_null());
    rt.db.append(
        &p,
        Action::Answer {
            task: task.clone(),
            round: 0,
            question: question.into(),
            text: "Include both final stations.".into(),
        },
    )?;
    let after = status()?;
    assert_eq!(after["view"]["tasks"][&task]["round"], 1);
    assert_eq!(after["gates"][&candidate], "tests");
    assert!(after["validation_queue"][&candidate].is_null());
    Ok(())
}
