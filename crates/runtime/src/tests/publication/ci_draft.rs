//! The owner restarts after a peer's independently reviewed proposal fails
//! required CI. The helper exercises the same recovery path as a live writer.
use super::*;
use crate::execute::recovery::{Work as Recovery, draft_context};
use crate::tests::persistence::{plan, profile, start_attempt, test_report};
use kithrail_project::{DraftEdits, Edit, Proposal, Tree};

// Compare the two eligible dual-role workers on the signed peer roster.
// Prefer the stronger fresh worker unless the correction would lose a vote.
fn forecast(v: &View, policy: &Policy, task: &str, coauthor: &str, fresh: &str, inherited: bool) {
    use kithrail_scheduler::{
        Capacity, Funding, assistance_preferences, preserve_reviewers, score,
    };
    let t = &v.tasks[task];
    let needs = &t.work.needs;
    let capacity = Capacity {
        authorized: true,
        available: true,
        isolated: true,
        funding: Some(Funding::LOCAL),
        architecture: needs.architecture.clone(),
        tools: needs.tools.clone(),
        cores: needs.cores,
        ram_mib: needs.ram_mib,
        disk_mib: needs.disk_mib,
        gpu: false,
        token_limit: needs.tokens,
        seconds: needs.seconds,
    };
    let at = now();
    let node = &v.agents[coauthor].node;
    let team: Vec<_> = v
        .agents
        .values()
        .filter(|agent| &agent.node == node)
        .map(|agent| (agent.clone(), capacity.clone()))
        .collect();
    let bid = |id: &str| score(v, t, &v.agents[id], &capacity, at, 1).unwrap();
    let mut bids = [bid(fresh), bid(coauthor)];
    bids[0].score = 900_000;
    bids[1].score = 800_000;
    preserve_reviewers(v, policy, node, &team, at, &mut bids);
    let mut choices = Map::from([(task.into(), BTreeSet::from([coauthor.into(), fresh.into()]))]);
    let gaps = assistance_preferences(v, policy, node, at, |_| true, &mut choices);
    assert_eq!(bids[0].review_path.unwrap().eligible, 2);
    if inherited {
        assert_eq!(bids[0].agent, coauthor);
        assert!(bids[1].review_path.unwrap().adjusted);
        assert_eq!(bids[1].review_path.unwrap().eligible, 1);
        assert_eq!(choices[task], BTreeSet::from([coauthor.to_owned()]));
        assert_eq!(gaps[task][fresh].eligible, 1);
    } else {
        assert_eq!(bids[0].agent, fresh);
        assert_eq!(choices[task].len(), 2);
        assert!(gaps.is_empty());
    }
}

pub(super) async fn exercise(
    rt: &Runtime,
    peer: &Store,
    tree: &Tree,
    reopened: &View,
    task: &str,
    coauthor: &str,
) -> Result<()> {
    let db = &rt.db;
    let p = &reopened.project;
    let original = reopened.ci_source(&reopened.tasks[task]).unwrap();
    assert_eq!(original.authors.len(), 2);
    assert!(original.authors.contains(coauthor));
    let charter = db.charter(p)?;
    let dual = original
        .reviews
        .keys()
        .find(|id| reopened.agents[*id].capabilities.contains("assist"))
        .unwrap();
    assert!(reopened.recovery(&reopened.tasks[task]).is_none());
    forecast(reopened, charter.current(), task, coauthor, dual, true);
    let writer = profile(db, p, &local(p, &["implement"]))?;
    assert!(!original.authors.contains(&writer));
    start_attempt(db, p, task, &writer, "first")?;
    let v = db.view(p)?;
    let t = &v.tasks[task];
    let Some((source, Recovery::Draft { edits, changed })) =
        rt.recover_work(&v, t, tree, Some("first")).await?
    else {
        bail!("the failed change must be an editable draft");
    };
    assert_eq!(source.id, original.attempt);
    assert!(changed.is_empty());
    let path = "demo/boarding.py";
    let failed = "def board(seats): return seats > 0\n";
    assert_eq!(edits.staged_text(path), Some(failed));
    let mut data = json!({"task":t.work,"staged":edits.state(),"turns_left":3});
    execute::steering::task_context(db, &v, t, true, 1024, &mut data)?;
    assert!(draft_context(&v, t, source, &changed, &mut data));
    assert_eq!(data["rejected_draft"], true);
    let prompt = prompts::implement(&data, 2048);
    for expected in [
        path,
        "check run 4821",
        "Inspect the staged files",
        "independent reviews",
    ] {
        assert!(prompt.prompt.contains(expected), "missing {expected}");
    }
    let bytes = serde_json::to_vec(&edits)?;
    assert!(
        DraftEdits::restore(tree, task, source.round, &bytes)
            .await
            .is_err()
    );
    let draft = db.put(p, &bytes)?;
    assert_ne!(draft, original.artifact);
    let checkpoint = |attempt: &str, id: &str, from: Option<&str>, suspend| Action::Checkpoint {
        attempt: attempt.into(),
        artifact: Some(id.into()),
        summary: "Recheck boarding edge cases in isolation.".into(),
        continued_from: from.map(str::to_owned),
        suspend,
    };
    let restore = |attempt: &str| checkpoint(attempt, &draft, Some(&source.id), false);
    let event = db.append(p, restore("first"))?;
    // An independent edit from this round can also be the first checkpoint.
    // Evaluate that signed alternative only on a separate projection.
    let mut own = DraftEdits::pinned(tree, task, t.round);
    own.stage(
        tree,
        vec![Edit {
            repo: "demo".into(),
            path: "boarding.py".into(),
            content: "def board(seats): return 1 <= seats\n".into(),
            remove: false,
        }],
    )
    .await?;
    let artifact = db.put(p, &serde_json::to_vec(&own)?)?;
    let independent = db.identity().sign(
        "event",
        Event {
            action: checkpoint("first", &artifact, None, true),
            ..event.value.clone()
        },
    );
    independent.verify("event", &independent.value.author)?;
    let mut alternate = v.clone();
    alternate.apply(&independent.hash(), &independent.value, charter.current())?;
    assert!(alternate.ci_draft(t, charter.current(), now()).is_some());
    let Some((current, Recovery::Draft { edits, .. })) =
        rt.recover_work(&alternate, t, tree, None).await?
    else {
        bail!("independent current draft must precede an old CI proposal");
    };
    assert!(current.contributors.is_empty());
    assert_eq!(current.id, "first");
    assert_eq!(edits.staged_text(path), own.staged_text(path));
    forecast(&alternate, charter.current(), task, coauthor, dual, false);

    // The event's references must still hold if another record sorts
    // in front of it on a peer. Ordinary reopen text never suffices.
    let mut withdrawn = charter.current().clone();
    withdrawn.allow_publish = false;
    assert!(v.ci_draft(t, &withdrawn, now()).is_none());
    forecast(&v, &withdrawn, task, coauthor, dual, false);
    let refused = |mut stale: View| {
        assert!(
            stale
                .ci_draft(&stale.tasks[task], charter.current(), event.value.time)
                .is_none()
        );
        forecast(&stale, charter.current(), task, coauthor, dual, false);
        assert!(
            stale
                .apply("stale", &event.value, charter.current())
                .is_err()
        );
    };
    let mut stale = v.clone();
    stale.publication_failure = None;
    refused(stale);
    let mut stale = v.clone();
    stale.spec.repos[0].revision = "d".repeat(40);
    refused(stale);
    let mut stale = v.clone();
    stale.paused = true;
    refused(stale);
    let mut stale = v.clone();
    stale.tasks.get_mut(task).unwrap().round += 1;
    refused(stale);
    let mut stale = v.clone();
    stale
        .candidates
        .get_mut(&original.id)
        .unwrap()
        .staged
        .get_mut("demo")
        .unwrap()
        .merge = Some("a".repeat(40));
    refused(stale);
    let restored = db.view(p)?;
    let first = &restored.attempts["first"];
    assert_eq!(first.contributors, original.authors);
    assert_eq!(first.restored_draft.as_ref(), Some(&draft));
    assert!(!restored.can_continue(t, "first", &draft));

    // A legacy worker could have saved an unchanged finished result
    // just before its duplicate check. It must trigger a fresh turn.
    let mut repeated = rt.load_change(&v, original)?;
    repeated.summary = "Another description of the same files.".into();
    let duplicate = db.put(p, &serde_json::to_vec(&repeated)?)?;
    db.append(p, checkpoint("first", &duplicate, None, true))?;
    db.rebuild(p)?;
    start_attempt(db, p, task, &writer, "second")?;
    let saved = db.view(p)?;
    let Some((old, Recovery::Draft { mut edits, .. })) = rt
        .recover_work(&saved, &saved.tasks[task], tree, Some("second"))
        .await?
    else {
        bail!("an identical prepared proposal must never replay");
    };
    assert_eq!(old.id, source.id);
    db.append(p, restore("second"))?;
    let fixed = "def board(seats): return seats >= 1\n";
    edits
        .stage(
            tree,
            vec![Edit {
                repo: "demo".into(),
                path: "boarding.py".into(),
                remove: false,
                content: fixed.into(),
            }],
        )
        .await?;
    let latest = db.put(p, &serde_json::to_vec(&edits)?)?;
    db.append(p, checkpoint("second", &latest, None, true))?;
    db.rebuild(p)?;
    start_attempt(db, p, task, &writer, "third")?;
    let fresh = db.view(p)?;
    let Some((old, Recovery::Draft { edits, .. })) = rt
        .recover_work(&fresh, &fresh.tasks[task], tree, Some("third"))
        .await?
    else {
        bail!("the writer's newer draft was lost");
    };
    assert_eq!(old.id, "second");
    assert_eq!(edits.staged_text(path), Some(fixed));
    // The newer signed checkpoint now carries its own contributors,
    // even when the earlier publication no longer supplies a draft.
    assert_eq!(fresh.recovery(&fresh.tasks[task]).unwrap().id, "second");
    forecast(&fresh, &withdrawn, task, coauthor, dual, true);
    db.append(p, checkpoint("third", &latest, Some("second"), false))?;
    let candidate = edits.candidate(tree, "Check for at least one whole seat.".into())?;
    rt.check_reviewed_edit(&fresh, &fresh.tasks[task], &candidate)?;
    let artifact = db.put(p, &serde_json::to_vec(&candidate)?)?;
    db.append(
        p,
        Action::Submit {
            attempt: "third".into(),
            artifact: artifact.clone(),
            changes: candidate.repositories(),
            coauthors: BTreeSet::new(),
            usage: Usage::default(),
            rebased_from: None,
        },
    )?;
    peer.ingest(p, &db.records(p, &db.record_ids(p)?)?)?;
    peer.rebuild(p)?;
    let synced = peer.view(p)?;
    let next = &synced.candidates[synced.attempts["third"].result.as_ref().unwrap()];
    let mut authors = original.authors.clone();
    authors.insert(writer);
    assert_eq!(next.authors, authors);
    assert!(next.reviews.is_empty() && next.checks.is_empty() && next.validator.is_none());
    assert_eq!(next.gate(synced.epoch, &synced.spec), Gate::Tests);
    assert!(synced.winner(task).is_none());
    assert_eq!(synced.publishing().unwrap().id, original.id);
    peer.append(
        p,
        Action::Validate {
            candidate: next.id.clone(),
            checks: vec![test_report(peer, &synced, &artifact, "", None)?],
        },
    )?;
    let result = peer.append(
        p,
        Action::Review {
            candidate: next.id.clone(),
            reviewer: coauthor.into(),
            approve: true,
            blocking: false,
            evidence: "The revised code requires one whole seat to board.".into(),
            reruns: vec![test_report(peer, &synced, &artifact, "", Some(coauthor))?],
            suggestion: None,
        },
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("self or duplicate review")
    );
    Ok(())
}

#[tokio::test]
async fn failed_rebase_recovers_only_its_own_signed_source_and_round() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("rebase"), Identity::generate())?;
    let (spec, _, mut objects) = kithrail_project::example()?;
    let manifest = serde_json::from_slice(&objects.pop().unwrap())?;
    let mut tree = Tree::restore(
        &spec,
        manifest,
        Arc::new(move |_| Ok(objects[0].clone())),
        65536,
    )?;
    tree.spec.publish = true;
    tree.spec.repos[0].inputs.push("time.txt".into());
    tree.spec.repos[0].writable.push("time.txt".into());
    let original_spec = tree.spec.clone();
    let p = db.create(original_spec.clone())?;
    db.change_policy(&p, |policy| policy.allow_publish = true)?;
    let author = profile(&db, &p, &local(&p, &["implement"]))?;
    let mut reviewers = vec![];
    for model in ["qwen3-1.7b-q8", "qwen3-4b-q4"] {
        let mut binding = local(&p, &["review"]);
        binding.model = model.into();
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.model.clone_from(&binding.model);
        }
        reviewers.push(profile(&db, &p, &binding)?);
    }
    db.append(
        &p,
        Action::Objective {
            id: "route".into(),
            revision: 1,
            title: "Require one available seat before boarding".into(),
            priority: Priority::Directed,
        },
    )?;
    let task = plan(&db, &p, "route", true)?;
    let sibling = task_id("route", 1, "additional");
    let submit = |change: &ChangeSet, attempt: &str, rebased_from: Option<Id>| -> Result<Id> {
        start_attempt(&db, &p, &change.task, &author, attempt)?;
        let artifact = db.put(&p, &serde_json::to_vec(change)?)?;
        db.append(
            &p,
            Action::Submit {
                attempt: attempt.into(),
                artifact: artifact.clone(),
                changes: change.repositories(),
                coauthors: BTreeSet::new(),
                usage: Usage::default(),
                rebased_from,
            },
        )?;
        let v = db.view(&p)?;
        let candidate = v.attempts[attempt].result.clone().unwrap();
        db.append(
            &p,
            Action::Validate {
                candidate: candidate.clone(),
                checks: vec![test_report(&db, &v, &artifact, "", None)?],
            },
        )?;
        for reviewer in &reviewers {
            db.append(
                &p,
                Action::Review {
                    candidate: candidate.clone(),
                    reviewer: reviewer.clone(),
                    approve: true,
                    blocking: false,
                    evidence: "The check confirms the requested boarding behavior.".into(),
                    reruns: vec![test_report(&db, &v, &artifact, "", Some(reviewer))?],
                    suggestion: None,
                },
            )?;
        }
        Ok(candidate)
    };
    let propose = |task: &str, path: &str, content: &str| {
        ChangeSet::create(
            &tree,
            task,
            Proposal {
                summary: format!("Update the requested behavior in {path}."),
                edits: vec![Edit {
                    repo: "demo".into(),
                    path: path.into(),
                    content: content.into(),
                    remove: false,
                }],
            },
        )
    };
    let text = "def board(seats): return seats > 0\n";
    let mut first = propose(&task, "boarding.py", text)?;
    let prior = submit(&first, "original", None)?;
    let landed = submit(&propose(&sibling, "time.txt", "18:30\n")?, "time", None)?;
    let base = tree.spec.repos[0].revision.clone();
    let merge = "a".repeat(40);
    let head = "b".repeat(40);
    db.append(
        &p,
        Action::Publication {
            candidate: landed.clone(),
            stage: Stage {
                repo: "demo".into(),
                base: base.clone(),
                head: head.clone(),
                pr: 1,
                merge: Some(merge.clone()),
            },
        },
    )?;
    db.append(
        &p,
        Action::Accept {
            candidate: landed.clone(),
            receipts: vec![Receipt {
                repo: "demo".into(),
                base,
                head,
                pr: 1,
                merge: merge.clone(),
            }],
        },
    )?;
    let next = db.view(&p)?;
    let reader = db.clone();
    let project = p.clone();
    let updated = tree
        .advance(
            vec![&next.candidates[&landed]],
            Arc::new(move |id| reader.get(&project, id)),
            65536,
        )
        .await?;
    first.spec = digest(&updated.spec);
    first.bases = updated.spec.revisions();
    let failed = submit(&first, "rebased", Some(prior.clone()))?;
    db.append(
        &p,
        Action::Publication {
            candidate: failed.clone(),
            stage: Stage {
                repo: "demo".into(),
                base: merge,
                head: "c".repeat(40),
                pr: 2,
                merge: None,
            },
        },
    )?;
    let staged = db.view(&p)?;
    db.append(
        &p,
        Action::ReopenAfterCheck {
            task: task.clone(),
            round: 0,
            reason: "The required check failed after rebase.".into(),
            failure: FailedPublication {
                candidate: failed.clone(),
                repo: "demo".into(),
                app_id: 1,
                run_id: 4821,
                journal: digest(&staged.candidates[&failed].staged),
                enrollment: digest("private test enrollment"),
            },
        },
    )?;
    db.rebuild(&p)?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let v = db.view(&p)?;
    let t = &v.tasks[&task];
    assert!(v.rebase_source(&prior, t, &author, &first.spec).is_err());
    assert_eq!(
        v.candidates[&prior].gate(v.epoch, &original_spec),
        Gate::Stale
    );
    assert_eq!(v.candidates[&failed].gate(v.epoch, &v.spec), Gate::Stale);
    let Some((old, Recovery::Draft { edits, .. })) = rt.recover_work(&v, t, &updated, None).await?
    else {
        bail!("failed automatic rebase did not restore its original edits");
    };
    assert_eq!(old.id, "rebased");
    assert_eq!(edits.staged_text("demo/boarding.py"), Some(text));
    assert!(v.winner(&task).is_none());
    let repeated = rt.check_reviewed_edit(&v, t, &first).unwrap_err();
    assert_eq!(
        repeated.downcast_ref(),
        Some(&execute::EditProblem::RepeatedCi)
    );
    let rejected = |copy: View| {
        assert!(rt.load_change(&copy, &copy.candidates[&failed]).is_err());
    };
    let mut copy = v.clone();
    copy.candidates.get_mut(&prior).unwrap().task = sibling;
    rejected(copy);
    let mut copy = v.clone();
    copy.candidates.get_mut(&prior).unwrap().round += 1;
    rejected(copy);
    let mut copy = v.clone();
    copy.candidates.get_mut(&prior).unwrap().reviews.clear();
    rejected(copy);
    let mut copy = v.clone();
    copy.candidates.get_mut(&landed).unwrap().reopened = true;
    rejected(copy);
    let mut copy = v.clone();
    copy.tasks.get_mut(&task).unwrap().round += 1;
    rejected(copy);
    Ok(())
}
