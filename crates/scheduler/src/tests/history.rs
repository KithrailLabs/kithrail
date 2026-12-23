use super::*;

fn recorded() -> (View, Agent) {
    let (a, _, task) = fixtures();
    let mut v = View::default();
    v.agents.insert(a.id(), a.clone());
    v.tasks.insert(task.id.clone(), task.clone());
    let attempt = Attempt {
        basis: digest(&v.spec),
        id: "a".into(),
        task: task.id.clone(),
        agent: a.id(),
        score: 100,
        until: 40,
        round: 0,
        started: true,
        epoch: v.epoch,
        updated: 10,
        contributors: Default::default(),
        restored_draft: None,
        checkpoint: None,
        artifact: None,
        suspended: false,
        failure: None,
        result: Some("c".into()),
        usage: Usage {
            input: 41,
            output: 7,
            ..Default::default()
        },
    };
    let candidate = Candidate {
        id: "c".into(),
        attempt: attempt.id.clone(),
        task: task.id,
        round: 0,
        spec: digest(&v.spec),
        epoch: v.epoch,
        artifact: "b".repeat(64),
        changes: Default::default(),
        authors: [a.id()].into(),
        risk: Risk::Routine,
        created: 13,
        checks: vec![Finding {
            failure: None,
            check: "test".into(),
            passed: false,
            proof: "d".repeat(64),
        }],
        validator: Some("validator".into()),
        weights: Map::new(),
        reviews: Map::new(),
        visual: None,
        permit: false,
        staged: Map::new(),
        receipts: Vec::new(),
        adopted: Vec::new(),
        published: false,
        reopened: false,
        rebased_from: None,
        measurement: None,
        invalidated_by: None,
    };
    v.attempts.insert(attempt.id.clone(), attempt);
    v.candidates.insert(candidate.id.clone(), candidate);
    (v, a)
}

fn vote(blocking: bool) -> Vote {
    Vote {
        reviewer: "reviewer".into(),
        family: "B".into(),
        weight: 1000,
        approve: false,
        blocking,
        evidence: "Rejected with recorded evidence".into(),
        visual: false,
        suggestion: None,
        reruns: vec![],
    }
}

#[test]
fn changing_the_project_does_not_erase_a_measured_failure() {
    let (mut v, a) = recorded();
    assert_eq!(v.candidates["c"].gate(v.epoch, &v.spec), Gate::Failed);
    assert_eq!(experience(&v, &a, None).personal.rejected, 1);
    v.spec.vision.push_str("A new direction");
    assert_eq!(v.candidates["c"].gate(v.epoch, &v.spec), Gate::Stale);
    let s = experience(&v, &a, Some("rust")).personal;
    assert_eq!((s.attempts, s.rejected, s.tokens), (1, 1, 48));
    assert_eq!(experience(&v, &a, Some("writing")).personal.attempts, 0);
    // No stale proof is a gate on new work.
    assert_eq!(failures(&v, &v.tasks["t"]), 0);
    v.candidates.get_mut("c").unwrap().checks[0].passed = true;
    assert_eq!(experience(&v, &a, None).personal.attempts, 0);
}

#[test]
fn one_point_at_the_review_threshold_changes_the_gate_and_failure_history() {
    // The desktop exercises these same two panels. Displaying 0.999 and
    // 1.001 as 1.00 would make the two decisions look identical.
    for (first, gate) in [(1000, Gate::Rejected), (1001, Gate::Approved)] {
        let (mut v, a) = recorded();
        let c = v.candidates.get_mut("c").unwrap();
        c.checks[0].passed = true;
        for (id, weight, approve) in [("a", first, true), ("b", 999, true), ("c", 1000, false)] {
            c.weights.insert(id.to_string(), weight);
            c.reviews.insert(
                id.to_string(),
                Vote {
                    reviewer: id.to_string(),
                    weight,
                    approve,
                    evidence: if approve {
                        "Stop order verified"
                    } else {
                        "Route labels are harder to read"
                    }
                    .into(),
                    ..vote(false)
                },
            );
        }
        assert_eq!(c.gate(v.epoch, &v.spec), gate);
        assert_eq!(
            experience(&v, &a, None).personal.rejected,
            if gate == Gate::Rejected { 1 } else { 0 }
        );
    }
}

#[test]
fn only_conclusive_rejections_survive_policy_changes() {
    let (mut v, a) = recorded();
    let c = v.candidates.get_mut("c").unwrap();
    c.checks[0].passed = true;
    c.reviews.insert("reviewer".into(), vote(false));
    v.epoch += 1;
    assert_eq!(experience(&v, &a, None).personal.attempts, 0);
    v.candidates
        .get_mut("c")
        .unwrap()
        .reviews
        .insert("reviewer".into(), vote(true));
    assert_eq!(experience(&v, &a, None).personal.rejected, 1);
    let mut colleague = a.clone();
    colleague.node = "c".repeat(64);
    assert_eq!(experience(&v, &colleague, None).version.rejected, 1);
    colleague.model = "another".into();
    assert_eq!(experience(&v, &colleague, None).family.rejected, 1);
}

#[test]
fn earlier_peer_clocks_are_not_a_failed_first_attempt() {
    let (mut v, a) = recorded();
    let c = v.candidates.get_mut("c").unwrap();
    c.checks[0].passed = true;
    let mut other = c.clone();
    other.created -= 4;
    other.id = "parallel".into();
    other.attempt = "earlier".into();
    c.published = true;
    let mut peer_attempt = v.attempts["a"].clone();
    peer_attempt.id = other.attempt.clone();
    peer_attempt.result = Some(other.id.clone());
    v.attempts.insert(peer_attempt.id.clone(), peer_attempt);
    v.candidates.insert(other.id.clone(), other);
    let s = experience(&v, &a, None).personal;
    assert_eq!((s.attempts, s.accepted, s.first_pass), (1, 1, 1));
    v.candidates.get_mut("parallel").unwrap().checks[0].passed = false;
    let s = experience(&v, &a, None).personal;
    assert_eq!((s.attempts, s.accepted, s.first_pass), (2, 1, 0));
}

#[test]
fn confirmed_guest_failures_earn_credit_without_training_model_priors() {
    let (mut v, a) = recorded();
    let mut reviewer = a.clone();
    reviewer.node = "d".repeat(64);
    let id = reviewer.id();
    v.agents.insert(id.clone(), reviewer.clone());
    let c = v.candidates.get_mut("c").unwrap();
    c.checks[0].passed = true;
    c.reviews.insert(
        id.clone(),
        Vote {
            reviewer: id.clone(),
            reruns: vec![Finding {
                check: "order".into(),
                passed: false,
                proof: "original".into(),
                failure: Some("tie".into()),
            }],
            ..vote(true)
        },
    );
    let before = experience(&v, &reviewer, None);
    assert_eq!(before.personal.confirmed_rejections, 0);
    v.reproductions.insert(
        "c".into(),
        Reproduction {
            event: "report".into(),
            device: "witness".into(),
            findings: vec![RecordedFinding {
                id: "tie-order".into(),
                check: "order".into(),
                finder: id.clone(),
                finder_device: reviewer.node.clone(),
                failure: "tie".into(),
                observation: Observation {
                    original: "original".into(),
                    proof: "independent".into(),
                    result: ObservationResult::Failed("tie".into()),
                },
                duplicate_of: None,
                challenge: None,
            }],
        },
    );
    let after = experience(&v, &reviewer, None);
    assert_eq!(after.personal.confirmed_rejections, 1);
    assert_eq!(after.personal.defect_reviews, 0);
    assert_eq!(after.personal.false_approvals, 0);
    assert_eq!((after.personal.accurate, after.personal.reviews), (0, 0));
    let another = experience(&v, &a, None);
    assert_eq!((another.version.accurate, another.version.reviews), (0, 0));
    assert_eq!(v.review_accuracy(&v.candidates["c"], &id), Some(true));
    v.reproductions.get_mut("c").unwrap().findings[0].duplicate_of = Some("previous".into());
    assert_eq!(
        experience(&v, &reviewer, None)
            .personal
            .confirmed_rejections,
        0
    );
}

#[test]
fn a_later_regression_reclassifies_dissent_without_changing_the_vote() {
    let (mut v, mut reviewer) = recorded();
    reviewer.node = "e".repeat(64);
    let id = reviewer.id();
    v.agents.insert(id.clone(), reviewer.clone());
    let change = v.candidates.get_mut("c").unwrap();
    change.checks[0].passed = true;
    change.published = true;
    change.reviews.insert(
        id.clone(),
        Vote {
            reviewer: id.clone(),
            ..vote(false)
        },
    );
    let observed = |history: &Experience| {
        let mut fit = Fit::learned(history);
        fit.review_sample(&history.personal, 4, 4);
        fit.review_order(1000)
    };
    let before = experience(&v, &reviewer, Some("rust"));
    assert_eq!(
        (before.personal.accurate, before.personal.defect_reviews),
        (0, 0)
    );
    assert_eq!(observed(&before), 600);

    v.candidates.get_mut("c").unwrap().reopened = true;
    let after = experience(&v, &reviewer, Some("rust"));
    assert_eq!(
        (after.personal.accurate, after.personal.defect_reviews),
        (1, 1)
    );
    assert_eq!(after.personal.false_approvals, 0);
    assert_eq!(after.personal.confirmed_rejections, 0);
    assert_eq!(observed(&after), 680);
    assert_eq!(observed(&experience(&v, &reviewer, Some("writing"))), 600);
    assert_eq!(v.candidates["c"].reviews[&id].weight, 1000);
}

#[test]
fn delayed_regression_recomputes_review_records_and_prediction() {
    let (mut v, a) = recorded();
    let mut reviewer = a.clone();
    reviewer.node = "d".repeat(64);
    v.agents.insert(reviewer.id(), reviewer.clone());
    let c = v.candidates.get_mut("c").unwrap();
    c.checks[0].passed = true;
    c.published = true;
    c.reviews.insert(
        reviewer.id(),
        Vote {
            reviewer: reviewer.id(),
            approve: true,
            ..vote(false)
        },
    );
    let prior = experience(&v, &a, None);
    assert_eq!((prior.version.reviews, prior.version.accurate), (1, 1));
    assert_eq!(prior.version.defect_reviews, 0);
    assert_eq!(experience(&v, &reviewer, None).personal.accurate, 1);
    let (_, cap, t) = fixtures();
    let before = score(&v, &t, &a, &cap, 100, 0).unwrap();
    v.candidates.get_mut("c").unwrap().reopened = true;
    let later = experience(&v, &a, None);
    assert_eq!((later.version.reviews, later.version.accurate), (1, 0));
    assert_eq!(
        (later.version.defect_reviews, later.version.false_approvals),
        (1, 1)
    );
    let personal = experience(&v, &reviewer, None);
    assert_eq!(Fit::learned(&personal).review_order(1000), 920);
    assert_eq!(Fit::learned(&later).review_order(1000), 1000);
    assert_eq!(experience(&v, &reviewer, None).personal.accurate, 0);
    assert_eq!(
        (
            later.personal.first_pass,
            later.personal.accepted,
            later.personal.reopened
        ),
        (0, 0, 1)
    );
    assert!(score(&v, &t, &a, &cap, 100, 0).unwrap().probability < before.probability);
}

#[test]
fn shared_bid_history_matches_individual_scores_in_each_domain() {
    let (mut v, a) = recorded();
    let (_, cap, t) = fixtures();
    v.spec.allowed_providers.insert(a.provider.clone());
    v.objectives.insert(
        t.objective.clone(),
        Objective {
            id: t.objective.clone(),
            title: "Several tasks".into(),
            priority: t.priority,
            revision: t.revision,
            created: t.created,
            planned: true,
        },
    );
    for i in 0..24 {
        let mut task = t.clone();
        task.id = format!("new-{i}");
        if i % 2 == 0 {
            task.work.domain = "writing".into();
        }
        v.tasks.insert(task.id.clone(), task);
    }
    let agents = [(a.clone(), cap.clone())];
    for slot in [0, 9] {
        let bids = queue(&v, &agents, 90, slot);
        assert_eq!(bids.len(), 25);
        for bid in bids {
            assert_eq!(
                bid,
                score(&v, &v.tasks[&bid.task], &a, &cap, 90, slot).unwrap()
            );
        }
    }
}

fn correction_fixture() -> (View, Agent, Capacity, Task) {
    let (mut view, agent) = recorded();
    let (_, cap, t) = fixtures();
    view.spec = ProjectSpec::observe("Timetable", "Keep timetables concise");
    view.spec.repos.push(Repository {
        name: "demo".into(),
        branch: "main".into(),
        remote: "fixture/demo".into(),
        revision: "a".repeat(40),
        inputs: vec!["src".into()],
        writable: vec!["src".into()],
        generated: vec![],
        excluded: vec![],
    });
    view.objectives.insert(
        t.objective.clone(),
        Objective {
            id: t.objective.clone(),
            title: t.work.title.clone(),
            priority: t.priority,
            revision: t.revision,
            created: 1,
            planned: true,
        },
    );
    view.goals.insert(
        t.objective.clone(),
        Goal {
            persistent: true,
            target: None,
        },
    );
    let a = view.attempts.get_mut("a").unwrap();
    a.basis = digest(&view.spec);
    view.candidates.get_mut("c").unwrap().spec = a.basis.clone();
    view.recovery_points.insert(t.id.clone(), a.id.clone());
    (view, agent, cap, t)
}

#[test]
fn local_rust_edit_samples_only_affect_matching_eligible_bids() {
    let (mut view, agent, mut cap, task) = correction_fixture();
    let mut fit = Fit {
        edits: Some(EditScores {
            first: 3,
            correction: 0,
        }),
        ..Default::default()
    };
    let offer = |v: &View, f: Fit, c: &Capacity| {
        matched_queue(
            v,
            &[(agent.clone(), c.clone())],
            70,
            1,
            &Map::from([(agent.id(), f)]),
        )
        .pop()
    };
    let plain = offer(&view, Fit::default(), &cap).unwrap();
    let retry = offer(&view, fit, &cap).unwrap();
    assert_eq!(
        retry.edit_evidence,
        Some(EditEvidence {
            correction: true,
            exact: 0
        })
    );
    assert!(retry.score < plain.score);
    assert_eq!(retry.probability, plain.probability);
    assert_eq!(retry.urgency, plain.urgency);
    view.tasks.get_mut(&task.id).unwrap().work.domain = "art".into();
    assert_eq!(offer(&view, fit, &cap), offer(&view, Fit::default(), &cap));
    view.tasks.get_mut(&task.id).unwrap().work.title =
        "Fix the size function in src/draw.rs.".into();
    assert_eq!(
        offer(&view, fit, &cap).unwrap().edit_evidence,
        retry.edit_evidence
    );
    view.candidates.clear();
    view.attempts.clear();
    view.recovery_points.clear();
    let first = offer(&view, fit, &cap).unwrap();
    assert_eq!(
        first.edit_evidence,
        Some(EditEvidence {
            correction: false,
            exact: 3
        })
    );
    assert!(first.score > offer(&view, Fit::default(), &cap).unwrap().score);
    cap.funding = None;
    assert!(offer(&view, fit, &cap).is_none());
    cap.funding = Some(Funding::LOCAL);
    fit.edits.as_mut().unwrap().first = 4;
    assert_eq!(offer(&view, fit, &cap), offer(&view, Fit::default(), &cap));
}

#[test]
fn continuity_preserves_reviewers_without_overriding_budget_or_hardware() {
    let (mut view, agent, mut cap, t) = correction_fixture();
    let a = view.attempts.get_mut("a").unwrap();
    a.result = None;
    a.artifact = Some("f".repeat(64));
    a.suspended = true;
    view.continuations.push(a.id.clone());
    view.candidates.clear();
    let mut other = agent.clone();
    other.node = "b".repeat(64);
    let normal = score(&view, &t, &other, &cap, 70, 1).unwrap();
    let repeat = score(&view, &t, &agent, &cap, 70, 1).unwrap();
    assert!(repeat.continuing && !normal.continuing);
    assert!(repeat.score > normal.score && repeat.score <= 1_000_000);
    assert_eq!(repeat.probability, normal.probability);
    let mut bids = queue(
        &view,
        &[(other.clone(), cap.clone()), (agent.clone(), cap.clone())],
        70,
        1,
    );
    assert_eq!(bids.remove(0), repeat);
    cap.available = false;
    assert_eq!(
        queue(
            &view,
            &[(agent.clone(), cap.clone()), (other, fixtures().1)],
            70,
            1
        ),
        vec![normal]
    );
    cap.available = true;
    cap.funding = Some(Funding::account(100, 100, None, 70, true));
    assert!(!score(&view, &t, &agent, &cap, 70, 1).unwrap().continuing);
    cap.funding = None;
    assert_eq!(score(&view, &t, &agent, &cap, 70, 1), Err("allowance"));
    cap.funding = Some(Funding::LOCAL);
    view.spec.vision.push_str("New project rules");
    assert!(!score(&view, &t, &agent, &cap, 70, 1).unwrap().continuing);
    assert_eq!(view.attempts_used(&t), 1);
}
