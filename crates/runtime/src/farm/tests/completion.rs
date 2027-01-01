//! A project-only payment uses ordinary, independently signed delivery
//! observations. The test worker supplies fixed prose and never runs a model.
use super::*;
use kithrail_project::ChangeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Challenge {
    challenge: Id,
}

fn sync(owner: &Store, peer: &Store, project: &str) -> Result<()> {
    peer.update(project, &owner.charter(project)?)?;
    peer.ingest(
        project,
        &owner.records(project, &owner.record_ids(project)?)?,
    )?;
    Ok(())
}

#[test]
fn funded_acceptance_signs_only_the_live_matching_permit() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Funded)?;
    let rt = &case.rt;
    let local = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let sample = |i: &Inspection| -> Result<Value> {
        let request = json!({"op":"farm","request":{"action":"accepted","inspection":i}});
        local.block_on(rt.control(serde_json::from_value(request)?))
    };
    let i: Inspection = serde_json::from_value(case.inspect()?)?;
    assert_eq!(sample(&i)?, json!({"pending":true}));
    let first = case.lease(&scheduler, 60)?;
    case.submit(&first)?;
    let (revision, clock, status) = {
        let state = rt.state.lock();
        (
            state.farm.revision,
            state.farm.observed,
            state.farm.status(),
        )
    };
    let original = Queue::load(&rt.db)?.conditions;
    let reply = sample(&i)?;
    let bytes = i.checked_acceptance(reply.clone())?;
    let v: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(v, reply);
    assert_eq!(
        v["value"],
        json!({
            "version":1, "device":rt.db.identity().id(), "inspection":digest(&i),
            "lease_id":first.value.nonce, "permit":digest(&first.value),
            "checked_at":v["value"]["checked_at"], "expires_at":first.value.expires_at
        })
    );
    assert!(v["value"]["checked_at"].as_u64().unwrap() >= first.value.issued_at);
    assert!(serde_json::from_value::<Signed<Permit>>(reply.clone()).is_err());
    let mut altered = reply.clone();
    altered["value"]["lease_id"] = json!(digest(&"another lease"));
    assert!(i.checked_acceptance(altered).is_err());
    for field in [
        "device",
        "project",
        "objective",
        "agent",
        "signer",
        "scope",
        "kind",
        "mode",
    ] {
        let mut changed = serde_json::to_value(&i)?;
        changed[field] = match field {
            "mode" => json!("reward"),
            "kind" => json!("review"),
            _ => json!(digest(&field)),
        };
        let other: Inspection = serde_json::from_value(changed)?;
        assert!(sample(&other).is_err());
        assert!(other.checked_acceptance(reply.clone()).is_err());
    }
    assert!(Queue::load(&rt.db)?.conditions == original);
    {
        let state = rt.state.lock();
        assert_eq!(state.farm.revision, revision);
        assert_eq!(state.farm.observed, clock);
        assert_eq!(state.farm.status(), status);
        assert!(state.jobs.is_empty());
    }
    let next = case.lease(&scheduler, 90)?;
    case.submit(&next)?;
    rt.farm_request(Request::Stop {
        id: first.value.nonce,
    })?;
    let renewed = sample(&i)?;
    assert_eq!(renewed["value"]["lease_id"], next.value.nonce);
    assert_eq!(renewed["value"]["permit"], digest(&next.value));
    rt.farm_request(Request::Stop {
        id: next.value.nonce,
    })?;
    assert!(sample(&i).is_err());
    assert_eq!(Queue::load(&rt.db)?.conditions.holds.len(), 1);
    rt.farm_request(Request::Revoke {
        project: case.project.clone(),
    })?;
    assert!(sample(&i).is_err());
    Ok(())
}

#[test]
fn funded_acceptance_never_reauthorizes_expired_or_disabled_work() -> Result<()> {
    let scheduler = Identity::generate();
    let sample = |case: &Example, i: &Inspection| {
        case.rt.farm_request(Request::Accepted {
            inspection: Box::new(i.clone()),
        })
    };
    let other = Example::mode(&scheduler.id(), Mode::Reward)?;
    let wrong: Inspection = serde_json::from_value(other.inspect()?)?;
    other.submit(&other.lease(&scheduler, 60)?)?;
    assert!(sample(&other, &wrong).is_err());

    let case = Example::mode(&scheduler.id(), Mode::Funded)?;
    let i: Inspection = serde_json::from_value(case.inspect()?)?;
    case.submit(&case.lease(&scheduler, 60)?)?;
    let key = target(&case.project, "goal");
    assert!(sample(&case, &i)?["value"].is_object());
    case.rt.state.lock().settings.contribution.enabled = false;
    assert!(sample(&case, &i).is_err());
    {
        let mut state = case.rt.state.lock();
        state.settings.contribution.enabled = true;
        state.farm.active.get_mut(&key).unwrap().deadline = Instant::now();
    }
    assert!(sample(&case, &i).is_err());
    // Sampling cannot cancel or refresh an expired permit. The normal
    // expiry pass withdraws it and the read-only query still refuses it.
    assert!(case.rt.state.lock().farm.active.contains_key(&key));
    case.rt.expire_farm();
    assert!(!case.rt.state.lock().farm.active.contains_key(&key));
    assert!(sample(&case, &i).is_err());
    Ok(())
}

pub(super) fn deliver(case: &Example, dir: &Path, permit: &Signed<Permit>) -> Result<()> {
    let challenge_file = dir.join("completion-request.json");
    let read_challenge = || -> Result<Id> {
        let Challenge { challenge } =
            serde_json::from_slice(&private_file(dir, "completion-request.json")?)?;
        ensure!(valid_hash(&challenge) && challenge != "0".repeat(64));
        Ok(challenge)
    };
    let prearranged = match std::env::var_os("KITHRAIL_TEST_FARM_ACCEPTED") {
        None => Some(read_challenge()?),
        Some(v) if v == "1" => {
            ensure!(
                !challenge_file.try_exists()?,
                "expected capture after acceptance"
            );
            None
        }
        _ => bail!("invalid funded acceptance test flag"),
    };
    ensure!(
        case.mode == Mode::Funded
            && permit.value.mode == Mode::Funded
            && permit.value.kind == case.kind()
            && case._reviewers.len() == if case.review_vote.is_some() { 4 } else { 3 }
            && case.view.spec.repos.is_empty()
            && case.view.spec.checks.is_empty(),
        "expected one funded document with independent witnesses"
    );
    let save = |name: &str, v: Value| -> Result<()> {
        kithrail_store::save_private(&dir.join(name), serde_json::to_vec(&v)?.as_slice())?;
        Ok(())
    };
    let rt = &case.rt;
    let owner = &rt.db;
    let project = &case.project;
    let nonce = &permit.value.nonce;
    let accepted = case.submit(permit)?;
    ensure!(accepted["id"] == nonce.as_str() && case.submit(permit).is_err());
    let local = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    if prearranged.is_none() {
        let inspection: Inspection = serde_json::from_slice(&private_file(dir, "inspect.json")?)?;
        let reply = local.block_on(rt.control(crate::control::Control::Farm {
            request: Request::Accepted {
                inspection: Box::new(inspection.clone()),
            },
        }))?;
        let bytes = inspection.checked_acceptance(reply)?;
        ensure!(serde_json::from_slice::<Value>(&bytes)?["value"]["lease_id"] == nonce.as_str());
        kithrail_store::save_private(&dir.join("funded-accepted.json"), bytes.as_slice())?;
    }
    save("accepted.json", json!({"id":nonce}))?;
    let challenge = if let Some(original) = prearranged {
        original
    } else {
        let start = Instant::now();
        while !challenge_file.try_exists()? {
            ensure!(
                start.elapsed() < Duration::from_secs(90) && now() < permit.value.expires_at,
                "timed out waiting for the accepted lease challenge"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        read_challenge()?
    };
    let mut job = case.job();
    let profile = |peer: &Store| Agent {
        node: peer.identity().id(),
        ..case.view.agents[&case.agent].clone()
    };
    for peer in &case._reviewers[1..] {
        sync(owner, peer, project)?;
        peer.append(
            project,
            Action::Profile {
                agent: profile(peer),
            },
        )?;
        owner.ingest(project, &peer.records(project, &peer.record_ids(project)?)?)?;
    }
    let active = |job: &Job| -> Result<()> {
        rt.pressure(health());
        let state = rt.state.lock();
        let view = owner.view(project)?;
        ensure!(state.farm.accepts(&view, job) && state.farm.excludes_issuance(&view, job));
        rt.check_farm_job(&state, &view, job)
    };
    // Only one role has a paid permit. In a review, peer 1 independently
    // authors the document and the owner must be unable to run that job.
    let (author, agent, attempt, score) = if case.review_vote.is_some() {
        {
            let state = rt.state.lock();
            ensure!(!state.farm.accepts(&case.view, &job));
            ensure!(rt.check_farm_job(&state, &case.view, &job).is_err());
        }
        let peer = &case._reviewers[1];
        sync(owner, peer, project)?;
        (peer, profile(peer).id(), "peer-document".to_owned(), 80)
    } else {
        active(&job)?;
        rt.record_reward_start(&job, &case.view)?;
        let Operation::Implement { attempt, score } = &job.op else {
            bail!("expected an implementation")
        };
        (owner, case.agent.clone(), attempt.clone(), *score)
    };
    author.append(
        project,
        Action::Claim {
            basis: None,
            task: case.task.clone(),
            agent,
            attempt: attempt.clone(),
            score,
            until: permit.value.expires_at,
        },
    )?;
    author.append(
        project,
        Action::Start {
            attempt: attempt.clone(),
        },
    )?;
    let edit = ChangeSet {
        version: 1, task: case.task.clone(), spec: digest(&case.view.spec),
        bases: case.view.spec.revisions(), changes: vec![],
        summary: "Keep query order for tied results. When Maple and Willow both score seven, a stable sort preserves Maple before Willow if Maple appeared first in the query.".into(),
    };
    edit.validate(&case.view.spec, &case.task)?;
    let artifact = author.put(project, &serde_json::to_vec(&edit)?)?;
    if case.review_vote.is_none() {
        active(&job)?;
    }
    author.append(
        project,
        Action::Submit {
            attempt: attempt.clone(),
            artifact: artifact.clone(),
            changes: Default::default(),
            coauthors: Default::default(),
            usage: Usage::default(),
            rebased_from: None,
        },
    )?;
    if case.review_vote.is_some() {
        ensure!(owner.put(project, &author.get(project, &artifact)?)? == artifact);
        owner.ingest(
            project,
            &author.records(project, &author.record_ids(project)?)?,
        )?;
    }
    let candidate = owner.view(project)?.attempts[&attempt]
        .result
        .clone()
        .context("no candidate")?;
    let observe = |daemon: &Runtime| daemon.attestation(project, "goal", Some(challenge.clone()));
    ensure!(observe(rt).is_err());
    let vote = |reviewer, approve: bool| {
        let evidence = if approve {
            "The example preserves query order when two scores tie. No repository changes are present."
        } else {
            "The two names are already alphabetical. Reverse them in the example to distinguish stable ordering from sorting by name."
        };
        Action::Review {
            candidate: candidate.clone(),
            reviewer,
            approve,
            blocking: false,
            reruns: vec![],
            suggestion: None,
            evidence: evidence.into(),
        }
    };
    let mut peers = vec![];
    for (i, db) in case._reviewers.iter().enumerate() {
        sync(owner, db, project)?;
        ensure!(db.put(project, &owner.get(project, &artifact)?)? == artifact);
        let peer = Runtime::new(
            db.clone(),
            case._dir.path().join(format!("observer-{i}")),
            None,
        )?;
        let view = db.view(project)?;
        let change = peer.load_change(&view, &view.candidates[&candidate])?;
        ensure!(change.summary == edit.summary && change.changes.is_empty());
        if i == 0 {
            let record = json!({"check":"scope","task":case.task,"spec":digest(&view.spec),
                                "artifact":artifact,"accepted":true});
            let proof = db.put(project, &serde_json::to_vec(&record)?)?;
            ensure!(owner.put(project, &db.get(project, &proof)?)? == proof);
            db.append(
                project,
                Action::Validate {
                    candidate: candidate.clone(),
                    checks: vec![Finding {
                        failure: None,
                        check: "scope".into(),
                        passed: true,
                        proof,
                    }],
                },
            )?;
        } else {
            let proof = &view.candidates[&candidate].checks[0].proof;
            ensure!(db.put(project, &owner.get(project, proof)?)? == *proof);
            peer.verify(&view, &view.candidates[&candidate])?;
            if let Some(approve) = case.review_vote.filter(|_| i == 1) {
                // The author observes the check but cannot vote. The paid
                // worker signs its own decision after verifying the result.
                let current = owner.view(project)?;
                rt.verify(&current, &current.candidates[&candidate])?;
                job.op = Operation::Review {
                    candidate: candidate.clone(),
                };
                active(&job)?;
                rt.record_reward_start(&job, &current)?;
                owner.append(project, vote(case.agent.clone(), approve))?;
            } else {
                // The second vote disagrees. A third independent approval
                // must be necessary before either verdict can be accepted.
                if i == 3 {
                    let split = &view.candidates[&candidate];
                    ensure!(split.reviews.len() == 2 && split.reviews_needed() == 1);
                    ensure!(observe(rt).is_err());
                }
                let approve = match (i, case.review_vote) {
                    (2, Some(first)) => !first,
                    _ => true,
                };
                db.append(project, vote(profile(db).id(), approve))?;
            }
        }
        owner.ingest(project, &db.records(project, &db.record_ids(project)?)?)?;
        peers.push(peer);
    }
    let approved = owner.view(project)?;
    let change = &approved.candidates[&candidate];
    rt.verify(&approved, change)?;
    assert_eq!(change.gate(approved.epoch, &approved.spec), Gate::Approved);
    let contribution_kind = match case.review_vote {
        None => ContributionKind::Authored,
        Some(approve) => {
            ensure!(change.reviews.len() == 3 && change.reviews[&case.agent].approve == approve);
            ensure!(change.reviews.values().filter(|v| v.approve).count() == 2);
            if approve {
                ContributionKind::Approved
            } else {
                ContributionKind::Objected
            }
        }
    };
    active(&job)?;
    owner.append(
        project,
        Action::Accept {
            candidate: candidate.clone(),
            receipts: vec![],
        },
    )?;
    let denied = rt
        .rewards(RewardRequest::Receipt {
            project: project.clone(),
            candidate: candidate.clone(),
            agent: case.agent.clone(),
            kind: Some(contribution_kind),
            contribution: None,
        })
        .unwrap_err();
    ensure!(
        denied.to_string().contains("no active registration"),
        "unexpected refusal: {denied}"
    );
    let signed = observe(rt)?;
    let result = &signed["value"]["result"];
    ensure!(result["tasks"][0]["status"] == "accepted_document");
    // Use the same witness verification and export boundary that a
    // project steward requests through the local control socket.
    let contribution = |daemon: &Arc<Runtime>| {
        local.block_on(daemon.control(crate::control::Control::Contribution {
            project: project.clone(),
            candidate: candidate.clone(),
        }))
    };
    if case.review_vote.is_none() {
        save("contribution-owner.json", contribution(rt)?)?;
    }
    for (i, peer) in peers.iter().enumerate() {
        sync(owner, &peer.db, project)?;
        let observed = observe(peer)?;
        ensure!(&observed["value"]["result"] == result);
        if i == 0 {
            save("contribution-peer-0.json", contribution(peer)?)?;
        } else if i == 1 && case.review_vote.is_some() {
            save("contribution-author.json", contribution(peer)?)?;
        }
        save(&format!("farm-peer-{i}.json"), observed)?;
    }
    save("farm-owner.json", signed)?;
    let status = rt.farm_request(Request::Status)?;
    ensure!(
        status["active"] == json!([])
            && status["holds"][0]["mode"] == "funded"
            && !Queue::load(owner)?.accepts(&case.view, &job)
            && now() < permit.value.expires_at
    );
    let mut result =
        json!({"id":nonce,"mode":"funded","accepted":true,"issuance_authorized":false});
    if let Some(approve) = case.review_vote {
        result["review_approved"] = json!(approve);
    }
    save("status.json", result)
}
