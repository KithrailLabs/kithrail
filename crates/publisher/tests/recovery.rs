//! Local Git fixture only. Exercises the publisher and its durable receipts
//! while keeping external repository credentials and network access out of CI.
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use kithrail_core::*;
use kithrail_identity::Identity;
use kithrail_project::{ChangeSet, Edit, Proposal, Tree};
use kithrail_publisher::*;
use kithrail_store::Store;
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("/usr/bin/git")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(dir)
        .output()?;
    ensure!(
        out.status.success(),
        "fixture failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}
struct Local<'a> {
    dir: &'a Path,
    offline: AtomicBool,
    consumer_failed: bool,
    closed: Vec<&'static str>,
    log: Mutex<Vec<String>>,
    drift: Option<&'a Path>,
}
#[async_trait]
impl Forge for Local<'_> {
    async fn verify_base(&self, r: &Repository) -> Result<()> {
        let original = self.dir.join(&r.name);
        let path = self
            .drift
            .filter(|_| r.name == "source")
            .unwrap_or(&original);
        ensure!(
            git(path, &["rev-parse", "main"])? == r.revision,
            "related branch moved"
        );
        Ok(())
    }
    async fn stage(&self, r: &Repository, c: &Candidate, changes: &ChangeSet) -> Result<Stage> {
        let root = self.dir.join(&r.name);
        let branch = format!("kithrail/{}", c.id);
        git(&root, &["checkout", "-qb", &branch, &r.revision])?;
        let edit = changes
            .changes
            .iter()
            .find(|v| v.repo == r.name)
            .context("missing fixture")?;
        assert_eq!(edit.path, "src/item.txt");
        fs::write(root.join("src/item.txt"), edit.bytes()?.unwrap())?;
        git(&root, &["commit", "-qam", "candidate"])?;
        let head = git(&root, &["rev-parse", "HEAD"])?;
        git(&root, &["checkout", "-q", "main"])?;
        self.log.lock().unwrap().push(format!("stage-{}", r.name));
        Ok(Stage {
            repo: r.name.clone(),
            base: r.revision.clone(),
            head,
            pr: 1,
            merge: None,
        })
    }
    async fn verify_staged(
        &self,
        r: &Repository,
        stage: &Stage,
        changes: &ChangeSet,
    ) -> Result<()> {
        let path = self.dir.join(&r.name);
        let edit = changes
            .changes
            .iter()
            .find(|v| v.repo == r.name)
            .context("missing edit")?;
        ensure!(
            git(&path, &["rev-parse", &format!("{}^", stage.head)])? == r.revision
                && git(&path, &["diff", "--name-only", &r.revision, &stage.head])? == edit.path
                && git(
                    &path,
                    &["rev-parse", &format!("{}:{}", stage.head, edit.path)]
                )? == kithrail_project::blob_hash(&edit.bytes()?.unwrap()),
            "unexpected staged bytes"
        );
        Ok(())
    }
    async fn inspect(&self, r: &Repository, c: &Candidate, stage: &Stage) -> Result<Status> {
        let path = self.dir.join(&r.name);
        ensure!(
            git(&path, &["rev-parse", &format!("kithrail/{}", c.id)])? == stage.head,
            "stale head"
        );
        let base = git(&path, &["rev-parse", "main"])?;
        if base == stage.base {
            if self.consumer_failed && r.name == "game" {
                return Ok(Status::CheckFailed(FailedCheck {
                    app_id: 17,
                    run_id: 492,
                }));
            }
            return Ok(Status::Ready);
        }
        ensure!(
            git(&path, &["rev-parse", "main^2"])? == stage.head,
            "unexpected merge"
        );
        Ok(Status::Merged(base))
    }
    async fn confirm_closed(
        &self,
        r: &Repository,
        c: &Candidate,
        stage: &Stage,
        failure: &FailedPublication,
    ) -> Result<bool> {
        let expected = if r.name == failure.repo {
            Status::CheckFailed(FailedCheck {
                app_id: failure.app_id,
                run_id: failure.run_id,
            })
        } else {
            Status::Ready
        };
        ensure!(
            self.inspect(r, c, stage).await? == expected,
            "unexpected stage state"
        );
        Ok(self.closed.contains(&r.name.as_str()))
    }
    async fn merge(&self, r: &Repository, _: &Candidate, stage: &Stage) -> Result<Id> {
        let path = self.dir.join(&r.name);
        ensure!(
            git(&path, &["rev-parse", "main"])? == stage.base,
            "stale base"
        );
        git(
            &path,
            &["merge", "-q", "--no-ff", "-m", "verified", &stage.head],
        )?;
        self.log.lock().unwrap().push(format!("merge-{}", r.name));
        if self.offline.swap(false, Ordering::SeqCst) {
            bail!("simulated lost response")
        }
        git(&path, &["rev-parse", "main"])
    }
}
struct Guard<'a> {
    db: &'a Store,
    project: &'a str,
    id: &'a str,
    enrollment: &'a Enrollment,
    cs: &'a ChangeSet,
}
impl Journal for Guard<'_> {
    fn confirm(&self) -> Result<()> {
        let view = self.db.view(self.project)?;
        authorize(
            self.enrollment,
            &self.db.identity().id(),
            &view,
            self.db.charter(self.project)?.current(),
            self.id,
            self.cs,
        )?;
        Ok(())
    }
    fn record(&self, s: &Stage) -> Result<()> {
        self.db.append(
            self.project,
            Action::Publication {
                candidate: self.id.into(),
                stage: s.clone(),
            },
        )?;
        Ok(())
    }
}

#[tokio::test]
async fn validated_multi_repo_feature_lands_once_after_response_loss() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let db = std::sync::Arc::new(Store::open(dir.join("db"), Identity::generate())?);
    let mut spec = ProjectSpec::observe("Test", "Verify independent integration");
    spec.publish = true;
    let mut roots = Map::new();
    let mut rules = Map::new();
    let mut edits = vec![];
    for (i, name) in ["source", "game"].into_iter().enumerate() {
        let root = dir.join(name);
        fs::create_dir_all(root.join("src"))?;
        fs::write(root.join("src/item.txt"), b"old\n")?;
        git(&root, &["init", "-q", "-b", "main"])?;
        git(&root, &["add", "src"])?;
        git(&root, &["commit", "-qm", "base"])?;
        let revision = git(&root, &["rev-parse", "HEAD"])?;
        roots.insert(name.into(), root);
        let remote = format!("fixture/{name}");
        rules.insert(
            name.into(),
            Protection {
                repository_id: i as u64 + 1,
                visibility: kithrail_publisher::Visibility::Private,
                remote: remote.clone(),
                branch: "main".into(),
                checks: Map::from([("verified".into(), 17)]),
            },
        );
        spec.repos.push(Repository {
            name: name.into(),
            remote,
            branch: "main".into(),
            revision,
            inputs: vec!["src".into()],
            excluded: vec![],
            writable: vec!["src".into()],
            generated: vec![],
        });
        edits.push(Edit {
            repo: name.into(),
            path: "src/item.txt".into(),
            content: "new\n".into(),
            remove: false,
        });
    }
    spec.checks.push(Check {
        name: "compatible".into(),
        repo: "game".into(),
        argv: vec!["test".into()],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    });
    let p = db.create(spec.clone())?;
    db.change_policy(&p, |p| p.allow_publish = true)?;
    let enrollment = Enrollment {
        app_id: 1,
        installation_id: 1,
        project: p.clone(),
        node: db.identity().id(),
        repositories: rules,
        expires: now() + 600,
    };
    let emit = |a| db.append(&p, a);
    let mut agents = vec![];
    for name in ["A", "B", "C", "D"] {
        let agent = Agent {
            generation: None,
            weight_license: None,
            node: db.identity().id(),
            provider: "local".into(),
            model: name.into(),
            family: name.into(),
            profile: Profile {
                personality: None,
                name: name.into(),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
            capabilities: ["review".into(), "implement".into()].into(),
            context: 8192,
        };
        agents.push(agent.id());
        emit(Action::Profile { agent })?;
    }
    emit(Action::Objective {
        id: "o".into(),
        title: "Coordinate change".into(),
        priority: Priority::Directed,
        revision: 1,
    })?;
    emit(Action::Plan {
        objective: "o".into(),
        revision: 1,
        tasks: vec![Work {
            key: "one".into(),
            title: "Shared feature".into(),
            criteria: vec!["compatible".into()],
            depends: vec![],
            risk: Risk::Routine,
            domain: "sim".into(),
            needs: Needs::default(),
        }],
    })?;
    let task = task_id("o", 1, "one");
    let tree = Tree::open(&spec, &roots, 2048).await?;
    let archive = tree.archive(|data| db.put(&p, data)).await?;
    let manifest = db.put(&p, &serde_json::to_vec(&archive)?)?;
    emit(Action::Snapshot {
        snapshot: Snapshot {
            spec: archive.spec.clone(),
            manifest,
            chunks: archive.chunks(),
            bytes: tree.total,
        },
    })?;
    let changes = ChangeSet::create(
        &tree,
        &task,
        Proposal {
            summary: "Compatible new feature".into(),
            edits,
        },
    )?;
    let artifact = db.put(&p, &serde_json::to_vec(&changes)?)?;
    emit(Action::Claim {
        basis: None,
        task: task.clone(),
        agent: agents[0].clone(),
        attempt: "a".into(),
        score: 100,
        until: now() + 300,
    })?;
    emit(Action::Start {
        attempt: "a".into(),
    })?;
    emit(Action::Submit {
        rebased_from: None,
        attempt: "a".into(),
        coauthors: Default::default(),
        changes: changes.repositories(),
        artifact,
        usage: Usage::default(),
    })?;
    let id = db.view(&p)?.attempts["a"].result.clone().unwrap();
    let guard = Guard {
        db: &db,
        project: &p,
        id: &id,
        enrollment: &enrollment,
        cs: &changes,
    };
    let vote = |n: usize, approve| Action::Review {
        candidate: id.clone(),
        reviewer: agents[n].clone(),
        approve,
        blocking: false,
        evidence: "Checked source and consumer".into(),
        suggestion: None,
        reruns: vec![Finding {
            failure: None,
            check: "compatible".into(),
            proof: digest(&("review", n)),
            passed: true,
        }],
    };
    assert!(emit(vote(1, true)).is_err());
    let proof = db.put(&p, b"test fixture only")?;
    emit(Action::Validate {
        candidate: id.clone(),
        checks: vec![Finding {
            failure: None,
            check: "compatible".into(),
            passed: true,
            proof,
        }],
    })?;
    assert!(emit(vote(0, true)).is_err());
    for invalid in 0..4 {
        let mut v = vote(1, true);
        let Action::Review {
            reruns, evidence, ..
        } = &mut v
        else {
            unreachable!()
        };
        match invalid {
            0 => reruns.clear(),
            1 => reruns[0].proof = db.view(&p)?.candidates[&id].checks[0].proof.clone(),
            2 => reruns[0].passed = false,
            _ => *evidence = "compatible".into(),
        }
        assert!(emit(v).is_err());
    }
    emit(vote(1, true))?;
    assert!(emit(vote(1, true)).is_err());
    emit(vote(2, false))?;
    assert!(guard.confirm().is_err());
    emit(vote(3, true))?;
    guard.confirm()?;
    let mut forge = Local {
        dir,
        offline: AtomicBool::new(true),
        consumer_failed: false,
        closed: vec![],
        log: Mutex::default(),
        drift: None,
    };
    let view = db.view(&p)?;
    assert_eq!(
        kithrail_publisher::read_receipts(&forge, &guard, &view, &view.candidates[&id], &changes)
            .await?,
        Outcome::Pending
    );
    assert!(forge.log.lock().unwrap().is_empty());
    // Observe each possible closure set against the same two private stages.
    // No inspection can merge or retire a partially closed publication.
    forge.consumer_failed = true;
    let Outcome::CheckFailed { stage, check } =
        publish(&forge, &guard, &view, &view.candidates[&id], &changes).await?
    else {
        bail!("missing failed consumer")
    };
    let view = db.view(&p)?;
    let old = &view.candidates[&id];
    let failure = FailedPublication {
        candidate: id.clone(),
        repo: stage.repo,
        app_id: check.app_id,
        run_id: check.run_id,
        journal: digest(&old.staged),
        enrollment: digest(&enrollment),
    };
    for closed in [vec![], vec!["source"], vec!["game"], vec!["source", "game"]] {
        forge.closed = closed;
        assert_eq!(
            verify_closed_set(&forge, &view.spec, old, &changes, &failure).await?,
            forge.closed.len() == 2
        );
    }
    assert_eq!(
        *forge.log.lock().unwrap(),
        vec!["stage-source", "stage-game"]
    );
    forge.closed.clear();
    forge.consumer_failed = false;
    let error = publish(&forge, &guard, &view, &view.candidates[&id], &changes)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("lost response"));
    let view = db.view(&p)?;
    assert_eq!(view.candidates[&id].staged.len(), 2);
    assert_eq!(view.publishing().unwrap().id, id);
    let before = forge.log.lock().unwrap().clone();
    assert_eq!(
        kithrail_publisher::read_receipts(&forge, &guard, &view, &view.candidates[&id], &changes)
            .await?,
        Outcome::Pending
    );
    assert_eq!(
        *forge.log.lock().unwrap(),
        before,
        "a receipt reader must never merge the ready consumer"
    );
    let view = db.view(&p)?;
    assert!(view.candidates[&id].staged["source"].merge.is_some());
    assert!(
        verify_closed_set(
            &forge,
            &view.spec,
            &view.candidates[&id],
            &changes,
            &failure
        )
        .await
        .is_err()
    );
    // The failure is genuine, but after a source merge an ordinary
    // correction would describe the wrong base. Keep the partial receipt.
    forge.consumer_failed = true;
    assert_eq!(
        publish(&forge, &guard, &view, &view.candidates[&id], &changes).await?,
        Outcome::Pending
    );
    assert_eq!(
        db.view(&p)?.candidates[&id].staged,
        view.candidates[&id].staged
    );
    assert_eq!(*forge.log.lock().unwrap(), before);
    forge.consumer_failed = false;
    let mut competing = view.clone();
    let mut other = competing.candidates[&id].clone();
    other.id = digest(&"other");
    other.staged.clear();
    competing.candidates.insert(other.id.clone(), other.clone());
    let blocked = authorize(
        &enrollment,
        &db.identity().id(),
        &competing,
        db.charter(&p)?.current(),
        &other.id,
        &changes,
    )
    .unwrap_err();
    assert!(blocked.to_string().contains("outstanding"));
    emit(Action::Pause { paused: true })?;
    assert!(
        kithrail_publisher::read_receipts(&forge, &guard, &view, &view.candidates[&id], &changes)
            .await
            .is_err()
    );
    assert!(
        publish(&forge, &guard, &view, &view.candidates[&id], &changes)
            .await
            .is_err()
    );
    emit(Action::Pause { paused: false })?;
    db.rebuild(&p)?;
    let view = db.view(&p)?;
    // The source response was lost. Its PR recovers the receipt, but the
    // branch then moves before the consumer can merge. Preserve evidence
    // and leave the consumer untouched until the bases are reconciled.
    git(
        dir,
        &["clone", "-q", "--no-hardlinks", "source", "advanced"],
    )?;
    let advanced = dir.join("advanced");
    git(
        &advanced,
        &["commit", "--allow-empty", "-qm", "Intervening change"],
    )?;
    forge.drift = Some(&advanced);
    let error = publish(&forge, &guard, &view, &view.candidates[&id], &changes)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("related branch moved"));
    assert_eq!(
        git(&dir.join("game"), &["rev-parse", "main"])?,
        spec.repos[1].revision
    );
    assert_eq!(
        *forge.log.lock().unwrap(),
        vec!["stage-source", "stage-game", "merge-source"]
    );
    let view = db.view(&p)?;
    assert!(view.candidates[&id].staged["source"].merge.is_some());
    assert!(view.candidates[&id].staged["game"].merge.is_none());
    forge.drift = None;
    let Outcome::Complete(receipts) =
        publish(&forge, &guard, &view, &view.candidates[&id], &changes).await?
    else {
        bail!("expected integration")
    };
    assert_eq!(
        *forge.log.lock().unwrap(),
        vec!["stage-source", "stage-game", "merge-source", "merge-game"]
    );
    emit(Action::Accept {
        candidate: id.clone(),
        receipts: receipts.clone(),
    })?;
    assert!(
        emit(Action::Accept {
            candidate: id.clone(),
            receipts
        })
        .is_err()
    );
    assert!(guard.confirm().is_err());
    db.rebuild(&p)?;
    let accepted = db.view(&p)?;
    assert_eq!(
        accepted.state(&accepted.tasks[&task], now()),
        State::Completed
    );
    assert!(accepted.publishing().is_none());
    let origin = &accepted
        .snapshot
        .as_ref()
        .context("missing original snapshot")?
        .spec;
    let (base, path) = accepted.publication_path(origin)?;
    assert_eq!(base, spec);
    assert_eq!(path.len(), 1);
    let actual = Tree::open(&accepted.spec, &roots, 2048).await?;
    let objects: kithrail_project::ReadObject = {
        let db = db.clone();
        let p = p.clone();
        std::sync::Arc::new(move |id| db.get(&p, id))
    };
    // Neither the old local tree nor the old encrypted archive contains
    // the new commit. Both can supply a verified base to the next attempt.
    let remote = Tree::restore(&base, archive, objects.clone(), 2048)?;
    assert!(
        tree.clone()
            .advance(
                path.clone(),
                std::sync::Arc::new(|_| Ok(b"tampered".to_vec())),
                2048
            )
            .await
            .is_err()
    );
    assert!(
        tree.clone()
            .advance(path.clone(), objects.clone(), 4)
            .await
            .is_err()
    );
    for previous in [tree, remote] {
        let view = previous
            .advance(path.clone(), objects.clone(), 2048)
            .await?;
        assert_eq!(view.spec, accepted.spec);
        assert_eq!(view.files, actual.files);
        assert_eq!(view.total, actual.total);
        let mut reader = view.reader();
        for name in view.files.keys() {
            assert_eq!(reader.read(name).await?, b"new\n");
        }
        let followup = ChangeSet::create(
            &view,
            "next",
            Proposal {
                summary: "Follow-up with the new basis".into(),
                edits: vec![Edit {
                    repo: "game".into(),
                    path: "src/item.txt".into(),
                    content: "next\n".into(),
                    remove: false,
                }],
            },
        )?;
        followup.validate_sources(&actual).await?;
        let rebuilt = view.archive(|data| db.put(&p, data)).await?;
        assert_eq!(rebuilt.spec, digest(&accepted.spec));
    }
    let mut broken = accepted.clone();
    broken.candidates.get_mut(&id).unwrap().receipts[0].merge = "f".repeat(40);
    assert!(broken.publication_path(origin).is_err());
    let mut changed = accepted.clone();
    changed.spec.vision.push_str(" new project direction");
    assert!(changed.publication_path(origin).is_err());
    for r in accepted.spec.repos {
        assert_eq!(r.revision, git(&dir.join(&r.name), &["rev-parse", "main"])?);
        assert_eq!(fs::read(dir.join(r.name).join("src/item.txt"))?, b"new\n");
    }
    emit(Action::Reopen {
        task: task.clone(),
        round: 0,
        accepted: Some(id.clone()),
        reason: "late regression".into(),
    })?;
    let reopened = db.view(&p)?;
    assert!(reopened.candidates[&id].reopened);
    assert_eq!(
        reopened.state(&reopened.tasks[&task], now()),
        State::Reopened
    );
    Ok(())
}
