use super::*;
use kithrail_identity::Identity;

#[test]
fn retry_eligibility_survives_the_bid_preview_limit() {
    let bid = |task: &str| Bid {
        agent: "worker".into(),
        task: task.into(),
        score: 1,
        probability: 1,
        exploring: false,
        continuing: false,
        edit_evidence: None,
        review_path: None,
        estimated_tokens: 1,
        estimated_seconds: 1,
        urgency: 1,
        funding: kithrail_scheduler::Funding::LOCAL,
        first_pass: 1,
        review_effort: 1,
    };
    let mut view = View::default();
    view.recovery_points.insert("fix".into(), "previous".into());
    let states = Map::from([
        ("fix".into(), State::Rejected),
        ("interrupted".into(), State::Suspended),
        ("held".into(), State::Suspended),
    ]);
    let mut group: Vec<_> = (0..128).map(|n| bid(&format!("item-{n}"))).collect();
    group.extend([bid("fix"), bid("interrupted")]);
    let mut preview = BidPreview::default();
    preview.add(group, &view, &states);
    assert_eq!(preview.offers.len(), 128);
    assert_eq!(preview.offers.last().unwrap().task, "item-127");
    assert_eq!(
        preview.retry_ready,
        BTreeSet::from(["fix".into(), "interrupted".into()])
    );
    // The next priority group retains its own preview allowance.
    preview.add(vec![bid("routine")], &view, &states);
    assert_eq!(preview.offers.len(), 129);
    assert_eq!(preview.offers.last().unwrap().task, "routine");
}

#[test]
fn signed_history_marks_failed_work_from_the_action_alone() {
    assert!(HistoryRow::failed(&Action::Failed {
        attempt: "first".into(),
        reason: "Private diagnostic".into(),
        usage: Usage::default(),
    }));
    assert!(!HistoryRow::failed(&Action::Objective {
        id: "goal".into(),
        title: "Attempt failed · improve this message".into(),
        revision: 1,
        priority: Priority::Directed,
    }));
    for passed in [true, false] {
        let action = Action::Validate {
            candidate: "change".into(),
            checks: vec![Finding {
                check: "scope".into(),
                passed,
                proof: digest("proof"),
                failure: None,
            }],
        };
        let event = Event {
            project: "project".into(),
            epoch: 1,
            policy: "policy".into(),
            author: "peer".into(),
            seq: 1,
            time: 42,
            parents: vec![],
            lamport: 1,
            action,
        };
        let row = HistoryRow::from_event(&View::default(), event, "record".into()).unwrap();
        assert_eq!(row.error, !passed);
        assert_eq!(row.summary.contains("failed"), !passed);
    }
    for (results, label, failed) in [
        (vec![ObservationResult::Passed], "passed", false),
        (
            vec![ObservationResult::Passed, ObservationResult::Inconclusive],
            "inconclusive",
            false,
        ),
        (
            vec![
                ObservationResult::Inconclusive,
                ObservationResult::Failed(digest("check")),
            ],
            "failed check",
            true,
        ),
    ] {
        let event = Event {
            project: "project".into(),
            epoch: 1,
            policy: "policy".into(),
            author: "peer".into(),
            seq: 1,
            time: 42,
            parents: vec![],
            lamport: 1,
            action: Action::Reproduce {
                candidate: "change".into(),
                observations: results
                    .into_iter()
                    .enumerate()
                    .map(|(n, result)| Observation {
                        original: digest(&("finding", n)),
                        proof: digest(&("proof", n)),
                        result,
                    })
                    .collect(),
            },
        };
        let row = HistoryRow::from_event(&View::default(), event, "record".into()).unwrap();
        assert_eq!(row.error, failed);
        assert!(row.summary.contains(label));
    }
}

// Both projects know the same reviewer. Control link observations directly so
// neither network timing nor a provider is needed to exercise the dashboard.
fn share(db: &Store, peer: &Store, name: &str) -> Result<Id> {
    let project = db.create(ProjectSpec::observe(name, "Check a timetable"))?;
    let invite = db.invite(
        &project,
        Grant {
            device: peer.identity().device(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    peer.join(&db.identity().id(), &invite)?;
    peer.ingest(&project, &db.records(&project, &db.record_ids(&project)?)?)?;
    let agent = prompts::agent(
        &crate::tests::local(&project, &["review"]),
        &peer.identity().id(),
        Profile {
            name: "Fixture Reviewer".into(),
            personality: None,
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    let profile = peer.append(&project, Action::Profile { agent })?;
    db.ingest(&project, &[profile])?;
    Ok(project)
}

fn link(peer: &Device, project: &str, last_sync: u64, online: bool) -> (Id, Link) {
    (
        format!("{project}/{}", peer.endpoint),
        Link {
            project: project.into(),
            endpoint: peer.endpoint.clone(),
            last_sync,
            online,
            ..Link::default()
        },
    )
}

#[test]
fn peer_presence_spans_projects_but_reviewers_stay_project_scoped() -> Result<()> {
    let home = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let db = Store::open(home.path().join("db"), Identity::generate())?;
    let peer = Store::open(other.path().join("db"), Identity::generate())?;
    let local = db.identity().device();
    let remote = peer.identity().device();
    let a = share(&db, &peer, "East")?;
    let b = share(&db, &peer, "West")?;
    let rt = Runtime::new(db, home.path().into(), None)?;
    let initial = rt.dashboard(None)?;
    assert_eq!(
        initial["peers"][&local.id],
        json!({"endpoint":local.endpoint, "online":true, "last_sync":0})
    );
    assert_eq!(
        initial["peers"][&remote.id],
        json!({"endpoint":remote.endpoint, "online":false, "last_sync":0})
    );

    let at = now();
    for (active, other) in [(&a, &b), (&b, &a)] {
        rt.state.lock().links = Map::from([link(&remote, active, at, true)]);
        let selected = rt.dashboard(Some(active))?;
        assert_eq!(selected["local_team"]["reviewers"], 1);
        let missing = rt.dashboard(Some(other))?;
        assert_eq!(missing["local_team"]["reviewers"], 0);
        assert_eq!(missing["peers"], selected["peers"]);
        assert_eq!(
            missing["peers"][&remote.id],
            json!({"endpoint":remote.endpoint, "online":true, "last_sync":at})
        );
        rt.state
            .lock()
            .links
            .extend([link(&remote, other, at - 300, true)]);
        let stale = rt.dashboard(Some(other))?;
        assert_eq!(stale["peers"], missing["peers"]);
        assert_eq!(stale["local_team"]["reviewers"], 0);
        assert_eq!(stale["links"].as_object().unwrap().len(), 2);
    }
    Ok(())
}

#[test]
fn stale_failed_and_revoked_links_do_not_keep_a_device_online() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("db"), Identity::generate())?;
    let peer = Identity::generate().device();
    let grant = Grant {
        device: peer.clone(),
        role: Role::Executor,
        trusted: true,
        expires: 0,
    };
    let a = db.create(crate::tests::project())?;
    let b = db.create(crate::tests::project())?;
    db.invite(&a, grant.clone(), 600)?;
    db.invite(&b, grant, 600)?;
    let rt = Runtime::new(db, home.path().into(), None)?;
    let at = now();
    rt.state.lock().links = Map::from([link(&peer, &a, at, false), link(&peer, &b, at - 60, true)]);
    let offline = rt.dashboard(Some(&b))?;
    assert_eq!(
        offline["peers"][&peer.id],
        json!({"endpoint":peer.endpoint, "online":false, "last_sync":at})
    );
    rt.state.lock().links.extend([link(&peer, &a, at, true)]);
    assert_eq!(rt.dashboard(Some(&b))?["peers"][&peer.id]["online"], true);
    rt.db.revoke(&a, &peer.id)?;
    let partial = rt.dashboard(Some(&b))?;
    assert_eq!(
        partial["peers"][&peer.id],
        json!({"endpoint":peer.endpoint, "online":false, "last_sync":at - 60})
    );
    assert_eq!(partial["links"].as_object().unwrap().len(), 1);
    rt.db.revoke(&b, &peer.id)?;
    let removed = rt.dashboard(Some(&a))?;
    assert!(removed["peers"].get(&peer.id).is_none());
    assert_eq!(removed["links"], json!({}));
    assert_eq!(removed["peers"][rt.db.identity().id()]["online"], true);
    Ok(())
}
