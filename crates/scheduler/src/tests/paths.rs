use super::*;

fn project(n: usize) -> (View, Policy, Vec<(Agent, Capacity)>) {
    let (mut v, author) = history::recorded();
    v.spec = ProjectSpec::observe("Test", "Keep independent review possible");
    v.spec.repos.push(Repository {
        name: "sorting".into(),
        remote: "local/sorting".into(),
        branch: "main".into(),
        revision: "a".repeat(40),
        inputs: vec!["src".into()],
        excluded: vec![],
        writable: vec!["src".into()],
        generated: vec![],
    });
    v.attempts.get_mut("a").unwrap().basis = digest(&v.spec);
    v.candidates.get_mut("c").unwrap().spec = digest(&v.spec);
    let t = &v.tasks["t"];
    v.objectives.insert(
        t.objective.clone(),
        Objective {
            id: t.objective.clone(),
            revision: t.revision,
            title: t.work.title.clone(),
            priority: t.priority,
            created: t.created,
            planned: true,
        },
    );
    v.recovery_points.insert(t.id.clone(), "a".into());
    v.goals.insert(
        t.objective.clone(),
        Goal {
            persistent: true,
            target: None,
        },
    );
    let mut grants = Map::new();
    let mut agents = vec![];
    for i in 0..n {
        let mut a = author.clone();
        if i > 0 {
            a.node = digest(&("node", i));
            a.model = format!("candidate{i}");
        }
        if i == 1 {
            a.family = "B".into();
        }
        a.capabilities.insert("review".into());
        grants.insert(
            a.node.clone(),
            Grant {
                role: if i == 0 { Role::Owner } else { Role::Executor },
                trusted: true,
                expires: 0,
                device: Device {
                    id: a.node.clone(),
                    endpoint: digest(&("endpoint", i)),
                    encryption: digest(&("key", i)),
                },
            },
        );
        v.agents.insert(a.id(), a.clone());
        agents.push((a, fixtures().1));
    }
    let policy = Policy {
        version: 1,
        project: v.project.clone(),
        owner: author.node.clone(),
        publisher: author.node.clone(),
        epoch: v.epoch,
        previous: "".into(),
        issued: 1,
        history: vec![],
        key_digest: digest("scope"),
        grants,
        allow_publish: false,
        public_reviews: None,
    };
    (v, policy, agents)
}

fn bids(v: &View, agents: &[(Agent, Capacity)]) -> Vec<Bid> {
    let mut bids = matched_queue(v, agents, 101, 1, &Map::new());
    assert_eq!(bids.len(), agents.len());
    // The fresh model is nominally the strongest author. All other things
    // being equal, prefer it only if enough independent reviewers remain.
    for b in &mut bids {
        b.score = if b.agent == agents[1].0.id() {
            900_000
        } else if b.agent == agents[0].0.id() {
            800_000
        } else {
            700_000
        };
    }
    order(&mut bids);
    bids
}

fn schedule(v: &View, p: &Policy, agents: &[(Agent, Capacity)]) -> Vec<Bid> {
    let mut b = bids(v, agents);
    preserve_reviewers(v, p, &agents[0].0.node, agents, 101, &mut b);
    b
}

#[test]
fn a_rejected_draft_preserves_its_independent_reviewers_without_forcing_reuse() {
    let (v, p, a) = project(3);
    assert!(v.recovery(&v.tasks["t"]).is_some());
    let q = schedule(&v, &p, &a);
    assert_eq!(q.len(), 3);
    assert_eq!(q[0].agent, a[0].0.id());
    assert_eq!(q[0].review_path.unwrap().eligible, 2);
    assert!(q[1].review_path.unwrap().adjusted);
    assert_eq!(q[1].review_path.unwrap().eligible, 1);
    let (mut v, p, a) = project(4);
    let q = schedule(&v, &p, &a);
    assert_eq!(q[0].agent, a[1].0.id());
    assert_eq!(q[0].score, 900_000);
    v.retired_agents.insert(a[3].0.id(), digest("retired"));
    let q = schedule(&v, &p, &a[..3]);
    assert_eq!(q[0].agent, a[0].0.id());
    // When there is no choice, do not starve an otherwise eligible handoff.
    let mut handoff = bids(&v, &a[..3]);
    handoff.retain(|b| b.agent == a[1].0.id());
    preserve_reviewers(&v, &p, &a[0].0.node, &a[..3], 101, &mut handoff);
    assert_eq!(handoff[0].score, 900_000);
    assert!(!handoff[0].review_path.unwrap().feasible());
}

#[test]
fn only_funded_local_reviewers_can_free_an_author_or_helper_to_contribute() {
    let (mut v, p, mut agents) = project(5);
    // A rejected draft has an author, a stronger dual-role replacement,
    // one independent peer, one local reviewer and a dedicated helper.
    for i in [1, 3, 4] {
        let agent = &mut agents[i].0;
        v.agents.remove(&agent.id());
        agent.node.clone_from(&p.owner);
        if i == 4 {
            agent.capabilities = ["assist".into()].into();
        } else if i == 3 {
            agent.capabilities = ["review".into()].into();
        } else {
            agent.capabilities.insert("assist".into());
        }
        v.agents.insert(agent.id(), agent.clone());
    }
    let author = agents[0].0.id();
    let dual = agents[1].0.id();
    let helper = agents[4].0.id();
    // No local budget is known for the remote peer. Its registration
    // still counts as a potential seat in both forecasts.
    agents[2].1.funding = None;
    let forecast = |team: &[(Agent, Capacity)]| {
        let mut q = bids(&v, &team[..2]);
        preserve_reviewers(&v, &p, &p.owner, team, 101, &mut q);
        let mut choices = Map::from([("t".into(), BTreeSet::from([dual.clone(), helper.clone()]))]);
        let funded = funded_local_agents(team);
        let gaps = assistance_preferences(
            &v,
            &p,
            &p.owner,
            101,
            |id| funded.contains(id),
            &mut choices,
        );
        (q, choices, gaps)
    };
    agents[3].1.funding = None;
    let (q, choices, gaps) = forecast(&agents);
    assert_eq!(q[0].agent, author);
    assert_eq!(q[0].review_path.unwrap().eligible, 2);
    assert_eq!(q[1].agent, dual);
    assert!(q[1].review_path.unwrap().adjusted);
    assert_eq!(q[1].review_path.unwrap().eligible, 1);
    assert_eq!(choices["t"], BTreeSet::from([helper.clone()]));
    assert_eq!(gaps["t"][&dual].eligible, 1);

    // Free local work needs no paid grant. With two other reviewers
    // available, either helper is safe and the strongest author wins.
    agents[3].1.funding = Some(Funding::LOCAL);
    let (q, choices, gaps) = forecast(&agents);
    assert_eq!(q[0].agent, dual);
    assert_eq!(q[0].review_path.unwrap().eligible, 2);
    assert_eq!(choices["t"], BTreeSet::from([dual, helper]));
    assert!(gaps.is_empty());
}

#[test]
fn assistance_spares_the_last_review_seat_even_when_the_panel_is_short() {
    let (mut v, p, agents) = project(3);
    let dual = agents[1].0.id();
    let helper = agents[2].0.id();
    for id in [&dual, &helper] {
        v.agents
            .get_mut(id)
            .unwrap()
            .capabilities
            .insert("assist".into());
    }
    v.agents
        .get_mut(&helper)
        .unwrap()
        .capabilities
        .remove("review");
    let mut choices = Map::from([("t".into(), BTreeSet::from([dual, helper.clone()]))]);
    // The author cannot vote. Neither answer leaves two votes today, but
    // using the dedicated helper leaves one fewer seat to recruit later.
    assistance_preferences(&v, &p, &agents[1].0.node, 101, |_| true, &mut choices);
    assert_eq!(choices.get("t"), Some(&BTreeSet::from([helper])));
}

#[test]
fn the_only_assistant_still_has_a_review_forecast() {
    let (mut v, p, agents) = project(4);
    let dual = agents[1].0.id();
    let planner = agents[3].0.id();
    v.agents
        .get_mut(&dual)
        .unwrap()
        .capabilities
        .insert("assist".into());
    v.agents
        .get_mut(&planner)
        .unwrap()
        .capabilities
        .remove("review");
    let forecast = |view: &View| {
        let mut choices = Map::from([("t".into(), BTreeSet::from([dual.clone()]))]);
        let missing =
            assistance_preferences(view, &p, &agents[1].0.node, 101, |_| true, &mut choices);
        assert!(choices.is_empty(), "a single helper has no alternate");
        missing
    };
    let shortage = forecast(&v)["t"][&dual];
    assert_eq!((shortage.eligible, shortage.required), (1, 2));
    assert!(!shortage.feasible());
    v.agents
        .get_mut(&planner)
        .unwrap()
        .capabilities
        .insert("review".into());
    assert!(forecast(&v).is_empty());
}

#[test]
fn advice_preserves_independent_seats_and_families_when_possible() {
    let (mut v, mut p, a) = project(4);
    let ids: Vec<_> = a.iter().map(|(agent, _)| agent.id()).collect();
    let responder = &ids[1];
    let dedicated = &ids[3];
    for id in [responder, dedicated] {
        v.agents
            .get_mut(id)
            .unwrap()
            .capabilities
            .insert("assist".into());
    }
    v.agents
        .get_mut(dedicated)
        .unwrap()
        .capabilities
        .remove("review");
    // The recovered draft already has an author. Selecting the dual-role
    // helper would leave only one independent reviewer.
    let candidates = Map::from([(
        "t".into(),
        BTreeSet::from([responder.clone(), dedicated.clone()]),
    )]);
    let mut choices = candidates.clone();
    let local = &a[1].0.node;
    assistance_preferences(&v, &p, local, 101, |_| true, &mut choices);
    assert_eq!(choices["t"], BTreeSet::from([dedicated.clone()]));
    // A locally screened reviewer cannot count toward a feasible panel.
    let mut choices = candidates.clone();
    assistance_preferences(&v, &p, local, 101, |_| false, &mut choices);
    assert!(choices.is_empty());
    // A separate validation operator is needed in a public project.
    p.public_reviews = Some(ReviewRoster {
        operators: a
            .iter()
            .map(|(agent, _)| (agent.node.clone(), digest(&agent.node)))
            .collect(),
        excluded: Default::default(),
    });
    let mut choices = candidates;
    assistance_preferences(&v, &p, local, 101, |_| true, &mut choices);
    assert!(choices.is_empty());

    let (mut v, p, a) = project(5);
    v.tasks.get_mut("t").unwrap().work.risk = Risk::High;
    let mut choices = Map::from([("t".into(), BTreeSet::from([a[1].0.id(), a[3].0.id()]))]);
    assistance_preferences(&v, &p, &a[1].0.node, 101, |_| true, &mut choices);
    // Both leave three seats, but only one leaves the second model family.
    assert_eq!(choices["t"], BTreeSet::from([a[3].0.id()]));
}

#[test]
fn draftless_handoff_reserves_only_the_current_prospective_author() {
    let (mut v, p, a) = project(4);
    let dual = a[1].0.id();
    let dedicated = a[3].0.id();
    v.agents
        .get_mut(&dedicated)
        .unwrap()
        .capabilities
        .remove("review");
    v.recovery_points.clear();
    v.candidates.clear();
    let draft = v.attempts.get_mut("a").unwrap();
    draft.result = None;
    draft.suspended = true;
    v.messages.push(Message {
        id: id(),
        time: 60,
        author: a[0].0.node.clone(),
        channel: Channel::Assistance("t".into()),
        agent: Some(a[0].0.id()),
        text: "Which timetable should I check?".into(),
        target: None,
        round: Some(0),
        reply_to: None,
        handoff: Some("a".into()),
        announcement: false,
    });
    let preferences = |view: &View| {
        let mut choices = Map::from([(
            "t".into(),
            BTreeSet::from([dual.clone(), dedicated.clone()]),
        )]);
        assistance_preferences(view, &p, &a[1].0.node, 201, |_| true, &mut choices);
        choices
    };
    assert!(v.recovery(&v.tasks["t"]).is_none());
    assert_eq!(preferences(&v)["t"], BTreeSet::from([dedicated.clone()]));
    // The two-minute assistance window elapsed. A new active claimant
    // replaces the draft-free requester as the likely author.
    let mut next = v.attempts["a"].clone();
    next.id = "b".into();
    next.agent = a[2].0.id();
    next.suspended = false;
    next.until = 400;
    v.attempts.insert(next.id.clone(), next);
    assert_eq!(preferences(&v)["t"], BTreeSet::from([dedicated.clone()]));
    v.messages.clear();
    v.attempts.clear();
    assert_eq!(preferences(&v)["t"].len(), 2);
}

#[test]
fn high_risk_family_and_validator_limits_and_assistance_are_respected() {
    let (mut v, mut p, a) = project(5);
    v.tasks.get_mut("t").unwrap().work.risk = Risk::High;
    let q = schedule(&v, &p, &a);
    assert_eq!(q[0].agent, a[0].0.id());
    let only_other = q
        .iter()
        .find(|b| b.agent == a[1].0.id())
        .unwrap()
        .review_path
        .unwrap();
    assert_eq!(only_other.eligible, 3);
    assert!(!only_other.families);
    v.messages.push(Message {
        id: id(),
        time: 60,
        author: a[2].0.node.clone(),
        channel: Channel::Assistance("t".into()),
        agent: Some(a[2].0.id()),
        text: "A reviewable observation".into(),
        target: None,
        round: Some(0),
        reply_to: Some(id()),
        handoff: None,
        announcement: false,
    });
    let q = schedule(&v, &p, &a);
    assert_eq!(q[0].review_path.unwrap().eligible, 3);
    v.messages[0].round = Some(1);
    let q = schedule(&v, &p, &a);
    assert_eq!(q[0].review_path.unwrap().eligible, 4);
    for (agent, _) in &a[1..] {
        p.grants.get_mut(&agent.node).unwrap().expires = 101;
    }
    assert!(
        schedule(&v, &p, &a)
            .iter()
            .all(|b| !b.review_path.unwrap().validator)
    );
}

#[test]
fn public_operators_cannot_share_validator_author_or_review_seats() {
    let (v, mut p, a) = project(4);
    let groups = ReviewRoster {
        operators: a
            .iter()
            .map(|(agent, _)| (agent.node.clone(), digest(&agent.node)))
            .collect(),
        excluded: Default::default(),
    };
    p.public_reviews = Some(groups.clone());
    let q = schedule(&v, &p, &a);
    assert_eq!(q[0].agent, a[0].0.id());
    let path = q[0].review_path.unwrap();
    assert!(path.feasible() && path.groups);
    assert_eq!(path.eligible, 2);
    for kind in 0..4 {
        let mut p = p.clone();
        let roster = p.public_reviews.as_mut().unwrap();
        match kind {
            0 => {
                roster
                    .operators
                    .insert(a[2].0.node.clone(), digest(&a[3].0.node));
            }
            1 => {
                roster.excluded.insert(digest(&a[3].0.node));
            }
            2 => {
                roster.operators.remove(&a[3].0.node);
            }
            _ => {
                p.grants.get_mut(&a[3].0.node).unwrap().trusted = false;
            }
        }
        assert!(
            schedule(&v, &p, &a)
                .iter()
                .all(|b| !b.review_path.unwrap().feasible())
        );
    }
}

#[test]
fn public_validation_preserves_both_routine_reviewers_without_inventing_a_vote() {
    let (mut v, mut p, agents) = project(4);
    let nodes = agents
        .iter()
        .map(|(a, _)| a.node.clone())
        .collect::<Vec<_>>();
    let mut c = v.candidates["c"].clone();
    c.validator = None;
    c.checks.clear();
    let spare = &nodes[3];
    v.agents
        .get_mut(&agents[3].0.id())
        .unwrap()
        .capabilities
        .remove("review");
    assert!(validation_preferences(&v, &p, &c, 101).is_empty());
    p.public_reviews = Some(ReviewRoster {
        operators: nodes.iter().map(|id| (id.clone(), digest(id))).collect(),
        excluded: Default::default(),
    });
    let rank = validation_preferences(&v, &p, &c, 101);
    assert_eq!(rank.len(), 3);
    assert!(!rank.contains_key(&nodes[0]));
    for reviewer in &nodes[1..3] {
        assert!(rank[spare] > rank[reviewer]);
        c.validator = Some(reviewer.clone());
        assert!(!remaining_reviewers(&v, &p, &c, 101, |_, _| true).feasible());
    }
    c.validator = Some(spare.clone());
    assert!(remaining_reviewers(&v, &p, &c, 101, |_, _| true).feasible());
    assert!(c.reviews.is_empty() && validation_preferences(&v, &p, &c, 101).is_empty());

    c.validator = None;
    p.public_reviews
        .as_mut()
        .unwrap()
        .operators
        .insert(spare.clone(), digest(&nodes[1]));
    let linked = validation_preferences(&v, &p, &c, 101);
    assert_eq!(linked[spare], linked[&nodes[1]]);
    p.grants.get_mut(spare).unwrap().expires = 101;
    assert!(!validation_preferences(&v, &p, &c, 101).contains_key(spare));
}

#[test]
fn higher_risk_validation_preserves_the_only_second_family() {
    let (v, mut p, agents) = project(5);
    let nodes = agents
        .iter()
        .map(|(a, _)| a.node.clone())
        .collect::<Vec<_>>();
    p.public_reviews = Some(ReviewRoster {
        operators: nodes.iter().map(|id| (id.clone(), digest(id))).collect(),
        excluded: Default::default(),
    });
    let mut c = v.candidates["c"].clone();
    c.validator = None;
    c.checks.clear();
    c.risk = Risk::High;
    let rank = validation_preferences(&v, &p, &c, 101);
    for node in &nodes[2..] {
        assert!(rank[node] > rank[&nodes[1]]);
        c.validator = Some(node.clone());
        assert!(remaining_reviewers(&v, &p, &c, 101, |_, _| true).feasible());
    }
    c.validator = Some(nodes[1].clone());
    assert!(!remaining_reviewers(&v, &p, &c, 101, |_, _| true).families);
}

#[test]
fn reranking_cannot_promote_a_metered_provider() {
    let (v, p, a) = project(3);
    let mut q = bids(&v, &a);
    q[2].funding.route = Route::Metered;
    q[2].score = 850_000;
    order(&mut q);
    let before = q.clone();
    preserve_reviewers(&v, &p, &a[0].0.node, &a, 101, &mut q);
    for (old, new) in before.iter().zip(&q) {
        assert_eq!(old.score, new.score);
        assert_eq!(old.agent, new.agent);
    }
}
