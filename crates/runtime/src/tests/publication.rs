//! Test transport for the complete scheduler → merge → signed receipt path.
//! This module exists only in the unit test binary. No service endpoint,
//! credentials, checkout of proposed code or configurable destination.
use super::*;
use kithrail_project::ChangeSet;
use kithrail_publisher::{Enrollment, Forge, Protection, Status};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::atomic::{AtomicBool, AtomicUsize},
};
mod ci_draft;
mod included_outage;
mod independent;
mod scheduler_repair;
pub(crate) use scheduler_repair::priority_examples;

pub(crate) struct Fixture {
    // Keeping the TempDir alive owns the only writable repository.
    dir: tempfile::TempDir,
    path: &'static str,
    origin: String,
    staged: AtomicUsize,
    merges: AtomicUsize,
    ci: Mutex<Status>,
    closed: AtomicBool,
    closure_poll: Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
    lose_reply: bool,
}

impl Fixture {
    fn new(source: &Path, origin: &str, path: &'static str, lose_reply: bool) -> Result<Self> {
        ensure!(
            matches!(
                path,
                "src/express.sh" | "boarding.py" | THREAD_TEST | scheduler_repair::FILE
            ),
            "fixture path"
        );
        let dir = tempfile::tempdir()?;
        git(
            dir.path(),
            &[
                "clone",
                "-q",
                "--bare",
                "--no-local",
                source.to_str().unwrap(),
                "result.git",
            ],
        )?;
        Ok(Self {
            dir,
            path,
            origin: origin.into(),
            staged: AtomicUsize::new(0),
            merges: AtomicUsize::new(0),
            ci: Mutex::new(Status::Ready),
            closed: AtomicBool::new(false),
            closure_poll: Mutex::new(None),
            lose_reply,
        })
    }

    fn command(&self, args: &[&str]) -> Result<String> {
        git(&self.dir.path().join("result.git"), args)
    }

    fn oid(&self, reference: &str) -> Result<Id> {
        self.command(&["rev-parse", "--verify", reference])
    }

    fn verify_result(&self, v: &View, c: &Candidate) -> Result<()> {
        self.verify_latest(v, c, 1)
    }

    fn verify_latest(&self, v: &View, c: &Candidate, expected: usize) -> Result<()> {
        ensure!(
            self.staged.load(Ordering::SeqCst) == expected
                && self.merges.load(Ordering::SeqCst) == expected,
            "stage or merge repeated"
        );
        ensure!(
            c.published
                && c.receipts.len() == 1
                && c.adopted.is_empty()
                && c.reviews.len() == 2
                && c.reviews.keys().all(|r| !c.authors.contains(r)),
            "missing independent acceptance"
        );
        let published = &c.receipts[0];
        ensure!(
            v.spec.repos[0].revision == published.merge
                && self.oid("main")? == published.merge
                && self.oid("main^1")? == published.base
                && self.oid("main^2")? == published.head
                && self.oid("main^{tree}")? == self.oid("main^2^{tree}")?,
            "receipt does not match the merge"
        );
        ensure!(
            self.command(&["diff", "--name-only", "main^1", "main"])? == self.path,
            "unreviewed files changed"
        );
        self.command(&["fsck", "--strict"])?;
        Ok(())
    }
}

#[async_trait]
impl Forge for Fixture {
    async fn verify_base(&self, repo: &Repository) -> Result<()> {
        ensure!(
            repo.name
                == if matches!(self.path, THREAD_TEST | scheduler_repair::FILE) {
                    "kithrail"
                } else {
                    "demo"
                }
                && repo.remote == self.origin
                && repo.branch == "main"
                && self.oid("main")? == repo.revision,
            "unexpected fixture identity or revision"
        );
        Ok(())
    }

    async fn stage(&self, repo: &Repository, c: &Candidate, edits: &ChangeSet) -> Result<Stage> {
        self.verify_base(repo).await?;
        ensure!(
            edits.changes.len() == 1 && c.reviews.len() == 2 && c.checks.iter().all(|r| r.passed),
            "a failed or unverified proposal reached the publisher"
        );
        let edit = &edits.changes[0];
        ensure!(
            edit.repo == repo.name && edit.path == self.path && !edit.executable,
            "unexpected fixture edit"
        );
        let bytes = edit.bytes()?.context("missing bytes")?;
        let raw = self.dir.path().join("content");
        fs::write(&raw, &bytes)?;
        let blob = self.command(&["hash-object", "-w", "--no-filters", raw.to_str().unwrap()])?;
        ensure!(
            blob == kithrail_project::blob_hash(&bytes),
            "published different bytes"
        );
        self.command(&["read-tree", &repo.revision])?;
        self.command(&[
            "update-index",
            "--add",
            "--cacheinfo",
            "100644",
            &blob,
            self.path,
        ])?;
        let tree = self.command(&["write-tree"])?;
        let head = self.command(&[
            "commit-tree",
            &tree,
            "-p",
            &repo.revision,
            "-m",
            "Verified candidate",
        ])?;
        let target = format!("refs/heads/kithrail/{}", c.id);
        self.command(&["update-ref", &target, &head, &"0".repeat(40)])?;
        let number = self.staged.fetch_add(1, Ordering::SeqCst) + 1;
        println!("staged reviewed head {head}");
        Ok(Stage {
            repo: repo.name.clone(),
            base: repo.revision.clone(),
            head,
            pr: number.try_into()?,
            merge: None,
        })
    }

    async fn verify_staged(&self, repo: &Repository, s: &Stage, edits: &ChangeSet) -> Result<()> {
        ensure!(
            edits.changes.len() == 1
                && self.command(&["diff", "--name-only", &repo.revision, &s.head])? == self.path
                && self.oid(&format!("{}:{}", s.head, self.path))?
                    == kithrail_project::blob_hash(&edits.changes[0].bytes()?.unwrap()),
            "result does not match the reviewed change"
        );
        Ok(())
    }

    async fn inspect(&self, repo: &Repository, c: &Candidate, s: &Stage) -> Result<Status> {
        ensure!(
            repo.remote == self.origin
                && repo.name == s.repo
                && s.base == repo.revision
                && self.oid(&format!("refs/heads/kithrail/{}", c.id))? == s.head
                && self.oid(&format!("{}^", s.head))? == s.base,
            "candidate branch moved"
        );
        let tip = self.oid("main")?;
        if tip == s.base {
            return Ok(self.ci.lock().clone());
        }
        ensure!(
            self.oid("main^1")? == s.base
                && self.oid("main^2")? == s.head
                && self.oid("main^{tree}")? == self.oid("main^2^{tree}")?,
            "base moved independently"
        );
        Ok(Status::Merged(tip))
    }

    async fn confirm_closed(
        &self,
        repo: &Repository,
        c: &Candidate,
        s: &Stage,
        failure: &FailedPublication,
    ) -> Result<bool> {
        let failed = kithrail_publisher::FailedCheck {
            app_id: failure.app_id,
            run_id: failure.run_id,
        };
        ensure!(
            failure.candidate == c.id
                && s.pr == 1
                && self.inspect(repo, c, s).await? == Status::CheckFailed(failed),
            "wrong original failed run"
        );
        let pause = self.closure_poll.lock().take();
        if let Some((started, resume)) = pause {
            started.notify_one();
            resume.notified().await;
        }
        Ok(self.closed.load(Ordering::SeqCst))
    }

    async fn merge(&self, repo: &Repository, c: &Candidate, s: &Stage) -> Result<Id> {
        ensure!(
            matches!(self.inspect(repo, c, s).await?, Status::Ready),
            "candidate is not current"
        );
        let tree = self.oid(&format!("{}^{{tree}}", s.head))?;
        let merge = self.command(&[
            "commit-tree",
            &tree,
            "-p",
            &s.base,
            "-p",
            &s.head,
            "-m",
            "Fixture merge",
        ])?;
        self.command(&["update-ref", "refs/heads/main", &merge, &s.base])?;
        let first = self.merges.fetch_add(1, Ordering::SeqCst) == 0;
        println!("merged reviewed head once at {merge}");
        if first && self.lose_reply {
            bail!("fixture lost the merge response")
        }
        Ok(merge)
    }
}

pub(super) fn enroll(
    rt: &Runtime,
    project: &str,
    source: &Path,
    path: &'static str,
    lose_reply: bool,
) -> Result<()> {
    let v = rt.db.view(project)?;
    let r = &v.spec.repos[0];
    let repo = Fixture::new(source, &r.remote, path, lose_reply)?;
    ensure!(rt.test_publisher.set(repo).is_ok(), "already enrolled");
    let enrollment = Enrollment {
        app_id: 1,
        installation_id: 1,
        project: project.into(),
        node: rt.db.identity().id(),
        expires: now()
            + if path == scheduler_repair::FILE {
                10_800
            } else {
                3600
            },
        repositories: Map::from([(
            r.name.clone(),
            Protection {
                repository_id: 1,
                visibility: kithrail_publisher::Visibility::Private,
                remote: r.remote.clone(),
                branch: r.branch.clone(),
                checks: Map::from([("private-vm".into(), 1)]),
            },
        )]),
    };
    let mut settings = rt.settings();
    let a = settings
        .projects
        .get_mut(project)
        .context("missing project")?;
    a.publication = Some(enrollment);
    a.publication_epoch = Some(v.epoch);
    rt.apply_settings(settings, None)
}

// A signed project and genuine private Git transport, with synthetic
// check reports from a second store. No client, model or guest may run.
#[tokio::test]
async fn publisher_without_a_guest_integrates_verified_peer_work_once() -> Result<()> {
    publish_peer_work(Status::Ready, 0).await
}

#[tokio::test]
async fn remote_ci_failure_reopens_once_and_preserves_the_staged_journal() -> Result<()> {
    publish_peer_work(
        Status::CheckFailed(kithrail_publisher::FailedCheck {
            app_id: 1,
            run_id: 4821,
        }),
        0,
    )
    .await
}

#[tokio::test]
async fn remote_ci_peer_repeats_retry_then_escalate_without_releasing_the_hold() -> Result<()> {
    let failed = Status::CheckFailed(kithrail_publisher::FailedCheck {
        app_id: 1,
        run_id: 4821,
    });
    publish_peer_work(failed.clone(), 1).await?;
    publish_peer_work(failed, ROUND_LIMIT).await
}

#[tokio::test]
async fn remote_ci_pending_keeps_the_original_round_and_approvals() -> Result<()> {
    publish_peer_work(Status::Waiting, 0).await
}

#[tokio::test]
async fn remote_ci_draft_survives_restart_and_preserves_authors_without_approvals() -> Result<()> {
    exercise_peer_publication(
        Status::CheckFailed(kithrail_publisher::FailedCheck {
            app_id: 1,
            run_id: 4821,
        }),
        0,
        true,
    )
    .await
}

async fn publish_peer_work(ci: Status, repeats: usize) -> Result<()> {
    exercise_peer_publication(ci, repeats, false).await
}

async fn exercise_peer_publication(ci: Status, repeats: usize, restore: bool) -> Result<()> {
    use super::persistence::{plan, profile, start_attempt, test_report};
    use kithrail_project::{Edit, Proposal};

    let home = tempfile::tempdir()?;
    let source = home.path().join("source");
    fs::create_dir(&source)?;
    git(&source, &["init", "-q", "-b", "main"])?;
    fs::write(
        source.join("boarding.py"),
        "def board(seats): return True\n",
    )?;
    fs::write(
        source.join("check_boarding.py"),
        "from boarding import board\nassert not board(0)\n",
    )?;
    fs::write(source.join("Cargo.lock"), "version = 4\n")?;
    git(&source, &["add", "."])?;
    git(&source, &["commit", "-qm", "Private source"])?;
    let mut spec = kithrail_project::example()?.0;
    spec.publish = true;
    spec.architecture = "x86_64".into();
    spec.repos[0].revision = git(&source, &["rev-parse", "HEAD"])?;
    spec.repos[0].inputs.push("Cargo.lock".into());
    spec.dependencies.push("demo/Cargo.lock".into());
    spec.cargo_roots
        .insert("demo/Cargo.lock".into(), vec!["demo".into()]);
    let db = Store::open(home.path().join("publisher"), Identity::generate())?;
    let worker = Store::open(home.path().join("worker"), Identity::generate())?;
    let p = db.create(spec.clone())?;
    db.change_policy(&p, |policy| policy.allow_publish = true)?;
    let invitation = db.invite(
        &p,
        Grant {
            device: worker.identity().device(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    worker.join(&db.identity().id(), &invitation)?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    rt.control(Control::SetupEnvironment {
        project: p.clone(),
        expected_limits: None,
        while_active: None,
        approved_spec: digest(&spec),
        validation: false,
        replicated: false,
        roots: Map::from([("demo".into(), source.clone())]),
    })
    .await?;
    let mut settings = rt.settings();
    assert!(!settings.contribution.enabled && settings.vm.is_none());
    assert!(!settings.projects[&p].validation && settings.projects[&p].publication.is_none());
    settings.contribution = enabled();
    rt.configure(settings)?;
    crate::intake::tests::submit_fixture(
        &rt,
        &p,
        "Require one available seat before boarding",
        false,
    )
    .await?;
    let v = db.view(&p)?;
    assert!(rt.cargo_problem(&v)?.is_some());
    let objective = v.origins.keys().next().unwrap();
    worker.ingest(&p, &db.records(&p, &db.record_ids(&p)?)?)?;
    let task = plan(&worker, &p, objective, false)?;
    let author = profile(&worker, &p, &local(&p, &["implement"]))?;
    let coauthor = if restore {
        let mut binding = local(&p, &["implement", "review", "assist"]);
        binding.model = "qwen2.5-coder-1.5b-q4".into();
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.model.clone_from(&binding.model);
        }
        Some(profile(&worker, &p, &binding)?)
    } else {
        None
    };
    let mut reviewers = vec![];
    for model in ["qwen3-1.7b-q8", "qwen3-4b-q4"] {
        let mut binding = local(&p, &["review"]);
        if restore && model == "qwen3-4b-q4" {
            binding
                .skills
                .extend(["implement", "assist"].map(str::to_owned));
        }
        binding.model = model.into();
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.model.clone_from(&binding.model);
        }
        reviewers.push(profile(&worker, &p, &binding)?);
    }
    let tree = rt.tree(&v).await?;
    let reviewed_change = |attempt: &str, content: &str| -> Result<Id> {
        start_attempt(&worker, &p, &task, &author, attempt)?;
        let change = ChangeSet::create(
            &tree,
            &task,
            Proposal {
                summary: if attempt.starts_with("repeat") && attempt != "repeat2" {
                    format!("A different description of boarding behavior for {attempt}.")
                } else {
                    "Require a free seat before boarding.".into()
                },
                edits: vec![Edit {
                    repo: "demo".into(),
                    path: "boarding.py".into(),
                    content: content.into(),
                    remove: false,
                }],
            },
        )?;
        let artifact = worker.put(&p, &serde_json::to_vec(&change)?)?;
        worker.append(
            &p,
            Action::Submit {
                attempt: attempt.into(),
                changes: change.repositories(),
                artifact: artifact.clone(),
                coauthors: coauthor.iter().cloned().collect(),
                usage: Usage::default(),
                rebased_from: None,
            },
        )?;
        let submitted = worker.view(&p)?;
        let candidate = submitted.attempts[attempt].result.clone().unwrap();
        assert_eq!(
            submitted.state(&submitted.tasks[&task], now()),
            if attempt == "late" {
                State::Integration
            } else {
                State::Validation
            }
        );
        assert!(submitted.candidates[&candidate].reviews.is_empty());
        let report = |reviewer| test_report(&worker, &v, &artifact, "", reviewer);
        worker.append(
            &p,
            Action::Validate {
                candidate: candidate.clone(),
                checks: vec![report(None)?],
            },
        )?;
        for reviewer in &reviewers {
            worker.append(
                &p,
                Action::Review {
                    candidate: candidate.clone(),
                    reviewer: reviewer.clone(),
                    approve: true,
                    blocking: false,
                    evidence: "The boarding rule now refuses passengers when no seats remain."
                        .into(),
                    reruns: vec![report(Some(reviewer))?],
                    suggestion: None,
                },
            )?;
        }
        Ok(candidate)
    };
    let candidate = reviewed_change("edit", "def board(seats): return seats > 0\n")?;
    db.ingest(&p, &worker.records(&p, &worker.record_ids(&p)?)?)?;
    let reviewed = db.view(&p)?;
    let approved = &reviewed.candidates[&candidate];
    assert_eq!(
        approved.gate(reviewed.epoch, &reviewed.spec),
        Gate::Approved
    );
    assert_eq!(approved.validator, Some(worker.identity().id()));
    let last = &approved.reviews[&reviewers[1]].reruns[0].proof;
    for id in worker.object_ids(&p)? {
        if &id != last {
            assert_eq!(db.put(&p, &worker.get(&p, &id)?)?, id);
        }
    }
    let sample = || {
        rt.pressure(Health {
            arch: "aarch64".into(),
            cores: 4,
            free_mib: 8192,
            total_mib: 16384,
            on_ac: Some(true),
            ..Default::default()
        });
    };
    let dispatch = || -> Result<()> {
        sample();
        rt.dispatch()
    };
    enroll(&rt, &p, &source, "boarding.py", true)?;
    *rt.test_publisher.get().unwrap().ci.lock() = ci.clone();
    dispatch()?;
    assert!(rt.state.lock().jobs.is_empty(), "missing peer proof");
    assert_eq!(&db.put(&p, &worker.get(&p, last)?)?, last);
    let mut paused = rt.settings();
    paused.contribution.enabled = false;
    rt.configure(paused)?;
    dispatch()?;
    assert!(rt.state.lock().jobs.is_empty(), "publisher paused");
    let mut resumed = rt.settings();
    resumed.contribution.enabled = true;
    rt.configure(resumed.clone())?;
    rt.withdraw_publisher(&p)?;
    dispatch()?;
    assert!(rt.state.lock().jobs.is_empty(), "publisher grant withdrawn");
    assert!(rt.configure(resumed.clone()).is_err());
    // Reinstall the disposable forge's test grant through the same
    // privileged path as enroll(). Generic settings must never restore it.
    rt.apply_settings(resumed, None)?;
    dispatch()?;
    {
        let state = rt.state.lock();
        assert_eq!(state.jobs.len(), 1);
        let job = state.jobs.values().next().unwrap();
        assert!(matches!(&job.op, Operation::Publish { candidate: id } if id == &candidate));
        assert!(job.provider.is_none() && state.settings.vm.is_none());
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        while !rt.state.lock().jobs.is_empty() {
            sample();
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await?;
    if ci != Status::Ready {
        let staged = db.view(&p)?;
        let remote = rt.test_publisher.get().unwrap();
        let stage = &staged.candidates[&candidate].staged["demo"];
        assert_eq!(remote.staged.load(Ordering::SeqCst), 1);
        assert_eq!(remote.merges.load(Ordering::SeqCst), 0);
        assert_eq!(remote.oid("main")?, stage.base);
        assert!(stage.merge.is_none());
        dispatch()?;
        assert!(rt.state.lock().jobs.is_empty());
        if ci == Status::Waiting {
            assert_eq!(staged.tasks[&task].round, 0);
            assert_eq!(staged.winner(&task).unwrap().id, candidate);
            // A receipt-only observer cannot convert a later failure into
            // a new assignment on the publisher's behalf.
            *remote.ci.lock() = Status::CheckFailed(kithrail_publisher::FailedCheck {
                app_id: 1,
                run_id: 4821,
            });
            assert!(!rt.recover_receipt(&p).await?);
            db.rebuild(&p)?;
            assert_eq!(db.view(&p)?.tasks[&task].round, 0);
            return Ok(());
        }
        // Keep the bare, private forge alive independently of the publisher.
        let restart = |mut rt: Arc<Runtime>, db: Store| -> Result<_> {
            let identity = db.identity().clone();
            let forge = Arc::get_mut(&mut rt)
                .context("publisher still active")?
                .test_publisher
                .take()
                .unwrap();
            drop(rt);
            drop(db);
            let db = Store::open(home.path().join("publisher"), identity)?;
            db.rebuild(&p)?;
            let rt = Runtime::new(db.clone(), home.path().into(), None)?;
            assert!(rt.test_publisher.set(forge).is_ok());
            Ok((rt, db))
        };
        let (rt, db) = restart(rt, db)?;
        let reopened = db.view(&p)?;
        assert_eq!(reopened.tasks[&task].round, 1);
        assert_eq!(
            reopened.state(&reopened.tasks[&task], now()),
            State::Reopened
        );
        assert!(reopened.winner(&task).is_none());
        assert_eq!(reopened.publishing().unwrap().staged["demo"], *stage);
        let finding = reopened
            .knowledge
            .values()
            .find(|note| note.links.contains(&candidate))
            .unwrap();
        assert!(finding.text.contains("check run 4821") && finding.text.contains(&stage.head));
        assert_eq!(finding.evidence, vec![approved.artifact.clone()]);
        assert_eq!(
            rt.publication_info(&reopened, db.charter(&p)?.current(), &rt.settings())["route"]["mode"],
            "reconcile"
        );
        worker.ingest(&p, &db.records(&p, &db.record_ids(&p)?)?)?;
        let guidance =
            crate::execute::steering::focused(&worker, &worker.view(&p)?, &task)?.unwrap();
        assert_eq!(guidance["text"], finding.text);
        if let Some(coauthor) = &coauthor {
            return ci_draft::exercise(&rt, &worker, &tree, &reopened, &task, coauthor).await;
        }
        for n in 1..=repeats {
            // Simulate a disconnected peer that already signed validation
            // and both votes. Only the second copy has the original summary.
            let duplicate = reviewed_change(
                &format!("repeat{n}"),
                "def board(seats): return seats > 0\n",
            )?;
            db.ingest(&p, &worker.records(&p, &worker.record_ids(&p)?)?)?;
            let prior = db.view(&p)?;
            rt.pressure(Health {
                arch: "aarch64".into(),
                cores: 4,
                free_mib: 8192,
                total_mib: 16384,
                on_ac: Some(true),
                ..Default::default()
            });
            if n == 1 {
                // Event delivery alone is not proof that the files match.
                assert!(!rt.recover_receipt(&p).await?);
                assert!(db.view(&p)?.candidates[&duplicate].repeated_ci.is_none());
            }
            for id in worker.object_ids(&p)? {
                db.put(&p, &worker.get(&p, &id)?)?;
            }
            let repeated = &prior.candidates[&duplicate];
            assert_eq!(repeated.artifact == approved.artifact, n == 2);
            let edit = rt.load_change(&prior, repeated)?;
            let problem = rt
                .check_reviewed_edit(&prior, &prior.tasks[&task], &edit)
                .unwrap_err();
            assert_eq!(
                problem.downcast_ref(),
                Some(&execute::EditProblem::RepeatedCi)
            );
            assert!(!rt.recover_receipt(&p).await?);
            db.rebuild(&p)?;
            let rejected = db.view(&p)?;
            let retry = &rejected.candidates[&duplicate];
            assert!(retry.repeated_ci.is_some());
            assert_eq!(retry.gate(rejected.epoch, &rejected.spec), Gate::Rejected);
            assert_eq!(digest(&retry.reviews), digest(&repeated.reviews));
            assert_eq!(digest(&retry.checks), digest(&repeated.checks));
            assert!(rejected.winner(&task).is_none());
            assert_eq!(rejected.publishing().unwrap().id, candidate);
            let t = &rejected.tasks[&task];
            assert_eq!(t.round, 1);
            assert_eq!(rejected.attempts_used(t), n);
            assert!(
                rt.previous_findings(&rejected, t)
                    .iter()
                    .any(|m| m.contains("failed required CI"))
            );
            let before = db.record_ids(&p)?;
            assert!(!rt.recover_receipt(&p).await?);
            assert_eq!(db.record_ids(&p)?, before);
            worker.ingest(&p, &db.records(&p, &before)?)?;
            worker.rebuild(&p)?;
            assert_eq!(digest(&worker.view(&p)?), digest(&rejected));
            if n == ROUND_LIMIT {
                assert_eq!(rejected.state(t, now()), State::Blocked);
                assert!(t.question.as_ref().unwrap().contains("run 4821"));
                assert_eq!(
                    rt.test_publisher
                        .get()
                        .unwrap()
                        .merges
                        .load(Ordering::SeqCst),
                    0
                );
                return Ok(());
            }
            assert_eq!(rejected.state(t, now()), State::Rejected);
        }
        let fresh = reviewed_change("repair", "def board(seats): return seats >= 1\n")?;
        db.ingest(&p, &worker.records(&p, &worker.record_ids(&p)?)?)?;
        for id in worker.object_ids(&p)? {
            db.put(&p, &worker.get(&p, &id)?)?;
        }
        db.rebuild(&p)?;
        let fixed = db.view(&p)?;
        assert_eq!(fixed.winner(&task).unwrap().id, fresh);
        assert_ne!(fresh, candidate);
        assert_eq!(fixed.publishing().unwrap().id, candidate);
        assert_eq!(fixed.tasks[&task].round, 1);
        assert_eq!(fixed.spec.repos[0].revision, stage.base);
        rt.verify(&fixed, &fixed.candidates[&fresh])?;
        rt.pressure(Health {
            arch: "aarch64".into(),
            cores: 4,
            free_mib: 8192,
            total_mib: 16384,
            on_ac: Some(true),
            ..Default::default()
        });
        rt.dispatch()?;
        assert!(
            rt.state.lock().jobs.is_empty(),
            "unreconciled stage must block new publication"
        );
        let (failure, proof) = fixed.publication_failure.as_ref().unwrap();
        assert_eq!(proof.run_id, 4821);
        let closure = Action::ConfirmClosed {
            candidate: candidate.clone(),
            failure: failure.clone(),
            correction: fresh.clone(),
            closed: fixed.candidates[&candidate].staged.clone(),
        };
        assert!(
            worker.append(&p, closure.clone()).is_err(),
            "publisher only"
        );
        let mut wrong = closure.clone();
        if let Action::ConfirmClosed { closed, .. } = &mut wrong {
            closed.get_mut("demo").unwrap().pr += 1;
        }
        assert!(db.append(&p, wrong).is_err());
        let charter = db.charter(&p)?;
        let eligible = |v: &View| v.approved_correction(charter.current(), now()).is_ok();
        assert!(eligible(&fixed));
        let mut legacy = fixed.clone();
        legacy.publication_failure = None;
        assert!(!eligible(&legacy));
        assert_eq!(legacy.publishing().unwrap().id, candidate);
        let mut cancelled = fixed.clone();
        cancelled.tasks.get_mut(&task).unwrap().cancelled = true;
        assert!(!eligible(&cancelled));
        let mut changed = fixed.clone();
        changed.spec.vision.push_str(" Revised direction.");
        assert!(!eligible(&changed));
        let mut partial = fixed.clone();
        partial
            .candidates
            .get_mut(&candidate)
            .unwrap()
            .staged
            .get_mut("demo")
            .unwrap()
            .merge = Some("d".repeat(40));
        assert!(!eligible(&partial));
        let mut stale = fixed.clone();
        stale.candidates.get_mut(&fresh).unwrap().reviews.clear();
        assert!(!eligible(&stale));
        let before = db.record_ids(&p)?;
        assert!(!rt.recover_receipt(&p).await?, "still open");
        assert_eq!(db.record_ids(&p)?, before);
        let forge = rt.test_publisher.get().unwrap();
        forge.closed.store(true, Ordering::SeqCst);
        let enrolled = rt.settings();
        rt.withdraw_publisher(&p)?;
        assert!(rt.recover_receipt(&p).await.is_err());
        let mut changed = enrolled.clone();
        changed
            .projects
            .get_mut(&p)
            .unwrap()
            .publication
            .as_mut()
            .unwrap()
            .installation_id += 1;
        rt.apply_settings(changed, None)?;
        assert!(rt.recover_receipt(&p).await.is_err());
        assert_eq!(db.record_ids(&p)?, before);
        rt.apply_settings(enrolled, None)?;
        // A complete pause/resume while the read is in flight invalidates
        // the observation even though the project is active again.
        let started = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        *forge.closure_poll.lock() = Some((started.clone(), resume.clone()));
        let change = async {
            started.notified().await;
            db.append(&p, Action::Pause { paused: true })?;
            db.append(&p, Action::Pause { paused: false })?;
            resume.notify_one();
            Ok::<_, anyhow::Error>(())
        };
        let (poll, changed) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(rt.recover_receipt(&p), change)
        })
        .await?;
        changed?;
        assert!(poll.is_err());
        assert_eq!(db.view(&p)?.publishing().unwrap().id, candidate);
        assert!(!rt.recover_receipt(&p).await?, "closure is not a merge");
        assert!(db.append(&p, closure).is_err(), "duplicate closure");
        assert_eq!(forge.merges.load(Ordering::SeqCst), 0);
        let (rt, db) = restart(rt, db)?;
        let released = db.view(&p)?;
        assert!(released.publishing().is_none());
        assert!(released.closed_publications.contains_key(&candidate));
        assert_eq!(released.candidates[&candidate].staged["demo"], *stage);
        assert!(released.candidates[&candidate].receipts.is_empty());
        assert_eq!(digest(&released.spec), digest(&fixed.spec));
        assert_eq!(digest(&released.intake), digest(&fixed.intake));
        assert_eq!(digest(&released.renewals), digest(&fixed.renewals));
        assert_eq!(released.winner(&task).unwrap().id, fresh);
        assert_eq!(
            released.candidates[&fresh].confirmed_correction.as_ref(),
            released.closed_publications.get(&candidate)
        );
        if repeats == 1 {
            // This peer has the repair but has not seen the publisher's
            // subsequent pause, resume, closure and decision. Its own signed
            // history advances independently before an old edit arrives.
            for n in 0..5 {
                worker.append(
                    &p,
                    Action::Message {
                        channel: Channel::Project,
                        agent: None,
                        text: format!("Peer work item {n} recorded during disconnection."),
                    },
                )?;
            }
            let late = reviewed_change("late", "def board(seats): return seats > 0\n")?;
            db.ingest(&p, &worker.records(&p, &worker.record_ids(&p)?)?)?;
            db.rebuild(&p)?;
            let mut ranked = db.view(&p)?;
            assert_eq!(ranked.candidates[&late].reviews.len(), 2);
            assert_eq!(ranked.winner(&task).unwrap().id, fresh);
            // Even a larger vote total cannot replace that selection.
            for vote in ranked
                .candidates
                .get_mut(&late)
                .unwrap()
                .reviews
                .values_mut()
            {
                vote.weight = 1200;
            }
            assert_eq!(ranked.winner(&task).unwrap().id, fresh);
        }
        let forge = rt.test_publisher.get().unwrap();
        *forge.ci.lock() = Status::Ready;
        let sample = || {
            rt.pressure(Health {
                arch: "aarch64".into(),
                cores: 4,
                free_mib: 8192,
                total_mib: 16384,
                on_ac: Some(true),
                ..Default::default()
            })
        };
        sample();
        rt.dispatch()?;
        tokio::time::timeout(Duration::from_secs(30), async {
            while !rt.state.lock().jobs.is_empty() {
                sample();
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await?;
        sample();
        assert!(rt.recover_receipt(&p).await?, "lost correction merge reply");
        assert!(!rt.recover_receipt(&p).await?);
        db.rebuild(&p)?;
        let delivered = db.view(&p)?;
        assert_eq!(delivered.publication_order, vec![fresh.clone()]);
        assert_eq!(delivered.tasks[&task].accepted.as_ref(), Some(&fresh));
        assert_eq!(forge.staged.load(Ordering::SeqCst), 2);
        assert_eq!(forge.merges.load(Ordering::SeqCst), 1);
        assert_eq!(forge.oid("main")?, delivered.spec.repos[0].revision);
        worker.ingest(&p, &db.records(&p, &db.record_ids(&p)?)?)?;
        worker.rebuild(&p)?;
        assert_eq!(digest(&worker.view(&p)?), digest(&delivered));
        if repeats == 1 {
            db.append(
                &p,
                Action::Reopen {
                    task: task.clone(),
                    round: 1,
                    accepted: Some(fresh),
                    reason: "A later regression needs another boarding check.".into(),
                },
            )?;
            worker.ingest(&p, &db.records(&p, &db.record_ids(&p)?)?)?;
            let next = worker.view(&p)?;
            assert!(next.winner(&task).is_none());
            assert_eq!(next.state(&next.tasks[&task], now()), State::Reopened);
            start_attempt(&worker, &p, &task, &author, "after-delivery")?;
            let active = worker.view(&p)?;
            assert_eq!(active.state(&active.tasks[&task], now()), State::Running);
        }
        return Ok(());
    }
    assert!(
        rt.state
            .lock()
            .feed
            .iter()
            .any(|row| row.message.contains("lost the merge response"))
    );
    sample();
    assert!(rt.recover_receipt(&p).await?);
    assert!(!rt.recover_receipt(&p).await?);
    db.rebuild(&p)?;
    let completed = db.view(&p)?;
    assert_eq!(
        completed.state(&completed.tasks[&task], now()),
        State::Completed
    );
    rt.test_publisher
        .get()
        .unwrap()
        .verify_result(&completed, &completed.candidates[&candidate])?;
    assert_eq!(
        git(&source, &["rev-parse", "HEAD"])?,
        spec.repos[0].revision
    );
    dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    Ok(())
}

pub(super) async fn check_peers(peers: &[Arc<Runtime>], v: &View, c: &Candidate) -> Result<()> {
    let owner = &peers[0];
    let forge = owner.test_publisher.get().unwrap();
    forge.verify_result(v, c)?;
    ensure!(
        owner
            .state
            .lock()
            .feed
            .iter()
            .any(|m| m.error && m.message.contains("lost the merge response")),
        "expected the temporary transport failure"
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        while !owner
            .state
            .lock()
            .feed
            .iter()
            .any(|m| !m.error && m.message.contains("Confirmed the previous merge"))
        {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .context("read-only confirmation failed to recover the signed receipt")?;
    ensure!(
        v.candidates.len() == 2
            && v.candidates.values().any(|other| other.id != c.id
                && other.checks.iter().any(|proof| !proof.passed)
                && other.staged.is_empty()),
        "failed change not preserved"
    );
    ensure!(
        forge.command(&["show", "main:src/express.sh"])? == "echo downtown",
        "wrong correction"
    );
    for receiver in &peers[1..] {
        receiver
            .sync_one(&owner.peer.as_ref().unwrap().address(&v.project))
            .await?;
        let replica = receiver.db.view(&v.project)?;
        ensure!(
            replica.spec == v.spec
                && replica.candidates[&c.id].receipts == c.receipts
                && replica.origins == v.origins
                && replica.intake_count(false) == v.intake_count(false),
            "publisher receipt did not converge"
        );
        let replay = receiver.tree(&replica).await?;
        ensure!(
            replay.reader().read("demo/src/express.sh").await? == b"echo downtown\n",
            "snapshot replay diverged"
        );
    }
    println!("failed revision blocked, three peers verified the sole merge after a lost response");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses four signed CPU models, the native VM service and a temporary bare Git repository"]
async fn model_driven_publication() -> Result<()> {
    automatic_exercise(Scenario::Single).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "uses three loopback peers, four CPU models, native VMs and a disposable Git publisher"]
async fn model_driven_publication_on_three_devices_after_lost_reply() -> Result<()> {
    automatic_exercise(Scenario::Distributed).await
}

const THREAD_TEST: &str = "crates/providers/tests/thread_budget.rs";

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "pinned Kithrail checkout, three loopback peers, four CPU models, VMs and local Git"]
async fn model_driven_publication_from_an_issue_on_kithrail_itself() -> Result<()> {
    automatic_exercise(Scenario::AddTest).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "four loopback operators, four CPU models, pinned Kithrail source and private guests"]
async fn model_driven_issue_with_separate_validation_and_review() -> Result<()> {
    automatic_exercise(Scenario::Independent { exchange: false }).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "driven by the optional Network fixture with a private observation exchange"]
async fn model_driven_issue_during_optional_outage() -> Result<()> {
    automatic_exercise(Scenario::Independent { exchange: true }).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "requires four real local models, private guests, disposable wallet and private KITH test network"]
async fn enrolled_model_driven_issue_through_a_settlement_outage() -> Result<()> {
    automatic_exercise(Scenario::Enrolled).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "three local peers, pinned registry downloads, four CPU models and six-crate Rust guests"]
async fn model_driven_repair_of_kithrail_scheduler() -> Result<()> {
    automatic_exercise(Scenario::Repair).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Single,
    Distributed,
    AddTest,
    Independent { exchange: bool },
    Enrolled,
    Repair,
}

impl Scenario {
    fn file(self) -> &'static str {
        match self {
            Self::Single | Self::Distributed => "boarding.py",
            Self::AddTest | Self::Independent { .. } | Self::Enrolled => THREAD_TEST,
            Self::Repair => scheduler_repair::FILE,
        }
    }
}

#[test]
fn optional_settlement_preserves_the_reviewed_project_and_file() {
    for scenario in [
        Scenario::Independent { exchange: false },
        Scenario::Independent { exchange: true },
        Scenario::Enrolled,
    ] {
        assert_eq!(scenario.file(), Scenario::AddTest.file());
        assert_eq!(scenario.file(), "crates/providers/tests/thread_budget.rs");
    }
    assert_ne!(Scenario::Single.file(), Scenario::Enrolled.file());
}

// Only fetch the specified local commit. No upstream remote, hooks, working
// edits, outside issue service, provider credentials or real publication.
fn self_fixture(repo: &Path, repair: bool) -> Result<ProjectSpec> {
    let src = std::path::PathBuf::from(std::env::var("KITHRAIL_SELF_CHECKOUT")?).canonicalize()?;
    let head = git(&src, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    ensure!(
        head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()),
        "expected a commit"
    );
    git(
        repo,
        &[
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.file.allow=always",
            "fetch",
            "--no-recurse-submodules",
            "--no-tags",
            "--depth=1",
            "-q",
            src.to_str().context("local source path")?,
            &head,
        ],
    )?;
    git(repo, &["checkout", "-q", "-B", "main", "FETCH_HEAD"])?;
    ensure!(
        git(repo, &["rev-parse", "HEAD"])? == head
            && git(repo, &["remote"])?.is_empty()
            && (repair || !repo.join(THREAD_TEST).exists()),
        "expected an independent checkout with the selected test scope"
    );
    println!("Checking Kithrail commit {head}");
    if repair {
        scheduler_repair::seed(repo)
    } else {
        kithrail_project::kithrail_template(true)
    }
}

/// The trace can leave the private test profile. Only aggregate counters and
/// these fixed labels are printable, including for unknown future statuses.
#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
enum ReviewPhase {
    Connecting,
    Queued,
    NonModel,
    Preparing,
    Loading,
    Prompt,
    Generating,
    Other,
}

impl ReviewPhase {
    fn active(phase: Option<&str>) -> Self {
        match phase {
            None => Self::NonModel,
            Some("Preparing local model") => Self::Preparing,
            Some("Loading weights") => Self::Loading,
            Some("Reading prompt") => Self::Prompt,
            Some("Generating") => Self::Generating,
            Some(_) => Self::Other,
        }
    }
}

#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
enum ReviewGate {
    System,
    Power,
    Idle,
    Temperature,
    Hot,
    Memory,
    Cpu,
    Gpu,
    CpuCooldown,
    GpuCooldown,
    Other,
}

impl ReviewGate {
    fn blocked(reason: &str) -> Self {
        match reason {
            "Waiting for a fresh system reading" => Self::System,
            "Waiting for a power reading" | "AC power required" => Self::Power,
            "Waiting for inactivity" => Self::Idle,
            "Waiting for a fresh temperature reading" => Self::Temperature,
            "Thermal pressure" => Self::Hot,
            "Memory pressure" | "Waiting for memory to settle" => Self::Memory,
            Contribution::CPU_LIMIT => Self::Cpu,
            Contribution::GPU_LIMIT => Self::Gpu,
            "Waiting for CPU load to settle" => Self::CpuCooldown,
            "Waiting for GPU load to settle" => Self::GpuCooldown,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Default)]
struct ReviewDiagnostics {
    phases: BTreeMap<ReviewPhase, usize>,
    resource_holds: BTreeMap<ReviewGate, usize>,
    cold_thread_caps: BTreeMap<u16, usize>,
    recently_interrupted: usize,
    max_load_retry_s: u64,
    max_other_retry_s: u64,
}

impl ReviewDiagnostics {
    fn retry(&mut self, retry: &Map<u64>, key: &str, provider: &str, at: u64) {
        let remaining = |k: &str| retry.get(k).copied().unwrap_or(0).saturating_sub(at);
        self.recently_interrupted += usize::from(remaining(&format!("review-interrupt/{key}")) > 0);
        if let Some(until) = workflow::load_retry::until(retry, key, at) {
            self.max_load_retry_s = self.max_load_retry_s.max(until - at);
        } else {
            self.max_other_retry_s = self.max_other_retry_s.max(remaining(key));
        }
        self.max_other_retry_s = self
            .max_other_retry_s
            .max(remaining(&format!("provider/{provider}")));
    }

    fn observe(&mut self, state: &Inner, node: &str, view: &View, c: &Candidate, at: u64) {
        for adapter in state.adapters.values() {
            let b = adapter.binding();
            let Endpoint::Local { worker } = &b.endpoint else {
                continue;
            };
            let id = workflow::identity(node, b);
            if b.disabled
                || !b.skills.contains("review")
                || !b.projects.contains(&view.project)
                || view.retired_agents.contains_key(&id)
                || !kithrail_scheduler::independent_reviewer(c, &id, &b.family)
            {
                continue;
            }
            let connecting = !view.agents.contains_key(&id);
            let key = if connecting {
                format!("{}/connect/{}", view.project, b.id)
            } else {
                format!("{}/review/{}/{id}", view.project, c.id)
            };
            let phase = if state.jobs.contains_key(&key) {
                ReviewPhase::active(state.progress.get(&key).and_then(|p| p.phase))
            } else if connecting {
                ReviewPhase::Connecting
            } else {
                ReviewPhase::Queued
            };
            *self.phases.entry(phase).or_default() += 1;
            self.retry(&state.retry, &key, &b.id, at);
            let gate = if state.fresh_reading(at) {
                state
                    .execution_rules()
                    .automatic_guest_blocked(&state.health, at, true)
                    .map(ReviewGate::blocked)
            } else {
                Some(ReviewGate::System)
            };
            if let Some(gate) = gate {
                *self.resource_holds.entry(gate).or_default() += 1;
            }
            // A running warm worker can have fewer threads. This is the
            // current upper bound for a cold start, never a requested change.
            if !worker.gpu {
                let cap = state
                    .cap_review_threads(worker.threads)
                    .min(adapter.retry_threads().unwrap_or(worker.threads));
                *self.cold_thread_caps.entry(cap).or_default() += 1;
            }
        }
    }
}

#[test]
fn review_diagnostics_are_bounded_and_omit_private_values() {
    let mut diagnostics = ReviewDiagnostics::default();
    let private = "sensitive-key-and-private-text";
    diagnostics
        .phases
        .insert(ReviewPhase::active(Some(private)), 1);
    diagnostics
        .resource_holds
        .insert(ReviewGate::blocked(private), 1);
    let retry = Map::from([
        (private.to_owned(), 145),
        (format!("{private}/load-hold"), 145),
        (format!("review-interrupt/{private}"), 600),
        (format!("provider/{private}"), 104),
    ]);
    diagnostics.retry(&retry, private, private, 100);
    assert_eq!(diagnostics.max_load_retry_s, 45);
    assert_eq!(diagnostics.max_other_retry_s, 4);
    assert_eq!(diagnostics.recently_interrupted, 1);
    assert!(!format!("{diagnostics:?}").contains(private));
    assert_eq!(
        ReviewPhase::active(Some("Reading prompt")),
        ReviewPhase::Prompt
    );
    assert_eq!(
        ReviewGate::blocked("Waiting for a fresh temperature reading"),
        ReviewGate::Temperature
    );
    assert_eq!(ReviewGate::blocked("Thermal pressure"), ReviewGate::Hot);
    let mut expired = ReviewDiagnostics::default();
    expired.retry(&retry, private, private, 600);
    assert_eq!(
        (
            expired.max_load_retry_s,
            expired.max_other_retry_s,
            expired.recently_interrupted
        ),
        (0, 0, 0)
    );
}

/// This fixture has two fixed review grants. If either device records a
/// local evidence hold, or the reviewers split, waiting longer cannot
/// produce a quorum. Do not retry a hold or grant another model access.
#[derive(Default)]
struct ReviewProgress {
    last: Option<(Id, usize, usize)>,
    reported_at: u64,
}

impl ReviewProgress {
    fn observe(
        &mut self,
        peers: &[Arc<Runtime>],
        started: usize,
        view: &View,
        seconds: u64,
    ) -> Result<()> {
        for c in view
            .candidates
            .values()
            .filter(|c| c.gate(view.epoch, &view.spec) == Gate::Review)
        {
            let approvals = c.reviews.values().filter(|r| r.approve).count();
            let current = (c.id.clone(), c.reviews.len(), approvals);
            let changed = self.last.as_ref() != Some(&current);
            if !changed && seconds.saturating_sub(self.reported_at) < 30 {
                continue;
            }
            self.reported_at = seconds;
            self.last = Some(current);
            let need = c.reviews_needed();
            let mut held = 0;
            let mut diagnostics = ReviewDiagnostics::default();
            for (index, peer) in peers.iter().enumerate() {
                let node = peer.db.identity().id();
                let local = crate::review_holds::ReviewHolds::read(&peer.db, &view.project)?;
                held += view
                    .agents
                    .iter()
                    .filter(|(id, a)| {
                        a.node == node
                            && !c.reviews.contains_key(*id)
                            && local.get(&c.id, id).is_some()
                    })
                    .count();
                let guard = peer.state.lock();
                if index < started {
                    diagnostics.observe(&guard, &node, view, c, now());
                }
                for job in guard.jobs.values().filter(
                    |job| matches!(&job.op,Operation::Review{candidate} if candidate==&c.id),
                ) {
                    if let Some(progress) = guard.progress.get(&job.key) {
                        println!(
                            "{seconds}s peer {index} reviewing, {} turns and {} response bytes",
                            progress.turns, progress.response_bytes
                        );
                    }
                }
            }
            println!("{seconds}s review diagnostics {diagnostics:?}");
            println!(
                "{seconds}s review progress. {} votes, {approvals} approvals, {need} still needed, {held} held",
                c.reviews.len()
            );
            require_review_capacity(c.reviews.len(), need, held)?;
        }
        Ok(())
    }
}

fn require_review_capacity(votes: usize, remaining: usize, held: usize) -> Result<()> {
    ensure!(
        votes + remaining <= 2,
        "the decision needs an additional independent reviewer outside the two-person test roster"
    );
    ensure!(
        votes + remaining + held <= 2,
        "a reviewer exhausted its evidence prompts on this candidate"
    );
    Ok(())
}

#[test]
fn closed_review_roster_distinguishes_missing_evidence_from_a_split() -> Result<()> {
    require_review_capacity(0, 2, 0)?;
    require_review_capacity(1, 1, 0)?;
    assert!(
        require_review_capacity(1, 1, 1)
            .unwrap_err()
            .to_string()
            .contains("evidence")
    );
    assert!(
        require_review_capacity(2, 1, 0)
            .unwrap_err()
            .to_string()
            .contains("additional")
    );
    Ok(())
}

async fn automatic_exercise(scenario: Scenario) -> Result<()> {
    let distributed = scenario != Scenario::Single;
    let grouped = matches!(scenario, Scenario::Independent { .. } | Scenario::Enrolled);
    // Both Network drivers release the challenge only after stopping their
    // validators. Keep the ordinary local-only runs and their evidence intact.
    let included = matches!(
        scenario,
        Scenario::Independent { exchange: true } | Scenario::Enrolled
    ) && std::env::var("KITHRAIL_TEST_INCLUDED_OUTAGE").as_deref() == Ok("1");
    let path = scenario.file();
    let own_source = matches!(path, THREAD_TEST | scheduler_repair::FILE);
    let repair = scenario == Scenario::Repair;
    // On ordinary teams the validator can be the first reviewer. Use a
    // dedicated device without model access for the public review policy.
    let first_reviewer = if grouped { 2 } else { 1 };
    let base = PathBuf::from(std::env::var("KITHRAIL_PUBLICATION_WEIGHTS")?);
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("original");
    fs::create_dir(&repo)?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    let mut spec = if own_source {
        self_fixture(&repo, repair)?
    } else {
        for (name, bytes) in [
            (
                "boarding.py",
                include_bytes!("../../../../examples/boarding/boarding.py").as_slice(),
            ),
            (
                "check_boarding.py",
                include_bytes!("../../../../examples/boarding/check_boarding.py").as_slice(),
            ),
        ] {
            fs::write(repo.join(name), bytes)?;
        }
        git(&repo, &["add", "boarding.py", "check_boarding.py"])?;
        git(&repo, &["commit", "-qm", "Boarding exercise"])?;
        kithrail_project::example()?.0
    };
    let original = git(&repo, &["rev-parse", "HEAD"])?;
    let project_source = spec.repos[0].name.clone();
    ensure!(
        project_source == if own_source { "kithrail" } else { "demo" },
        "publication fixture and project disagree before dispatch"
    );
    spec.repos[0].revision = original.clone();
    spec.repos[0].remote = format!("fixture/{project_source}");
    spec.publish = true;
    if included {
        spec.allowed_providers
            .extend(["codex", "cursor"].map(String::from));
    }
    let mut peers = Vec::new();
    for i in 0..(if distributed { first_reviewer + 2 } else { 1 }) {
        let dir = tmp.path().join(format!("device-{i}"));
        fs::create_dir(&dir)?;
        let db = Store::open(dir.join("db"), Identity::generate())?;
        let peer = if distributed {
            Some(Peer::loopback(db.clone(), 0).await?)
        } else {
            None
        };
        peers.push(Runtime::new(db, dir, peer)?);
    }
    let rt = &peers[0];
    let project = rt.db.create(spec.clone())?;
    if !grouped {
        rt.db.change_policy(&project, |p| p.allow_publish = true)?;
    }
    for receiver in &peers[1..] {
        let ticket = rt.db.invite(
            &project,
            Grant {
                device: receiver.db.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            3600,
        )?;
        receiver.db.join(&rt.db.identity().id(), &ticket)?;
    }
    if grouped {
        independent::configure(&peers, &project)?;
    }
    let catalog = kithrail_inference::catalog()?;
    // Compare two verified rosters without giving an author a review seat.
    let (author, independent) = if repair {
        scheduler_repair::roster()?
    } else {
        ("qwen2.5-coder-1.5b-q4", "qwen3-4b-q4")
    };
    for (i, node) in peers.iter().enumerate() {
        if i > 0 {
            node.sync_one(&rt.peer.as_ref().unwrap().address(&project))
                .await?;
        }
        for other in &peers {
            if !Arc::ptr_eq(node, other) {
                node.peer
                    .as_ref()
                    .unwrap()
                    .pair(&other.peer.as_ref().unwrap().address(&project))?;
            }
        }
        let mut assignment = Assignment::new(spec.clone());
        assignment.validation = !distributed || i == 1;
        if i == 0 {
            assignment
                .roots
                .insert(project_source.clone(), repo.clone());
        } else {
            assignment.replicated_input = true;
        }
        let mut environment = environment(&node.home)?;
        if own_source {
            // The real application allows a 600 s guest. The deliberately
            // small 180 s fixture cannot take a plan estimated at 300 s.
            environment.limits = Limits::default();
        }
        if repair {
            scheduler_repair::configure(&mut environment, &spec)?;
        }
        let mut settings = Settings {
            vm: Some(environment),
            contribution: Contribution {
                enabled: true,
                idle_seconds: if own_source {
                    Contribution::default().idle_seconds
                } else {
                    0
                },
                slots: 1,
                ..Default::default()
            },
            projects: Map::from([(project.clone(), assignment)]),
            ..Default::default()
        };
        for (name, role, device) in [
            ("qwen3-0.6b-q8", "classify", 0),
            (author, "implement", 0),
            ("qwen3-1.7b-q8", "review", first_reviewer),
            (independent, "review", first_reviewer + 1),
        ] {
            if distributed && i != device {
                continue;
            }
            let model = catalog
                .iter()
                .find(|m| m.name == name)
                .context("missing model")?;
            let mut binding = local(&project, &[role]);
            binding.id = name.into();
            binding.model = name.into();
            binding.family = model.family.clone();
            binding.context = model.context;
            let Endpoint::Local { worker } = &mut binding.endpoint else {
                unreachable!()
            };
            worker.model = name.into();
            worker.weights = base.join(&model.file);
            worker.gpu = false;
            model.verify(&worker.weights).await?;
            settings.bindings.insert(binding.id.clone(), binding);
        }
        node.configure(settings)?;
        if repair {
            scheduler_repair::prepare(node, &project, i).await?;
        }
        if i == 0 {
            if !grouped {
                enroll(rt, &project, &repo, path, distributed)?;
            }
            if distributed {
                let preview = rt.preview_share(&project, None, "", 0).await?;
                ensure!(
                    preview["recipients"]
                        .as_array()
                        .is_some_and(|r| r.len() == peers.len() - 1),
                    "unexpected recipients"
                );
                rt.share(&project, preview["id"].as_str()).await?;
            }
        }
    }
    // A new issue is eligible only after the real implementing model
    // chose a profile and the owner explicitly enabled that identity.
    let enrollment = if scenario == Scenario::Enrolled {
        Some(independent::Enrollment::prepare(rt, &project, author).await?)
    } else {
        None
    };
    let start = std::time::Instant::now();
    if own_source {
        crate::intake::tests::submit_fixture(
            rt,
            &project,
            if repair {
                scheduler_repair::REQUEST
            } else {
                include_str!("../../../../examples/kithrail-regression.txt").trim()
            },
            !grouped,
        )
        .await?;
    }
    let observation = if grouped {
        let exchange = matches!(scenario, Scenario::Independent { exchange: true });
        Some(independent::Observation::begin(rt, &project, exchange, enrollment).await?)
    } else {
        None
    };
    let interruption = if included {
        Some(included_outage::interrupt_and_restart(&mut peers, &project).await?)
    } else {
        None
    };
    let rt = &peers[0];
    let mut services = vec![tokio::spawn(rt.clone().run())];
    let deadline = match scenario {
        Scenario::Single => 1800,
        Scenario::Repair => 7200,
        _ => 3000,
    };
    let outcome=tokio::time::timeout(Duration::from_secs(deadline),async{
        if !own_source { rt.control(Control::Objective {
            project: project.clone(),
            title: kithrail_project::SAMPLE_TITLE.trim().to_owned(),
            priority: Priority::Directed,
            from_baseline: None,
            goal: Some(GoalInput {
                expected: digest(&rt.db.view(&project)?.spec),
                persistent: true,
                target: None,
            }),
        }).await?; }
        let mut last=String::new();
        let mut shown=false;
        let mut proposed=None;
        let mut diagnosed=repair.then(|| scheduler_repair::Diagnostics::new(&repo)).transpose()?;
        let mut reviews=ReviewProgress::default();
        loop {
            let status=rt.control(Control::Status{project:Some(project.clone()),focus:None}).await?;
            let jobs=status["jobs"].as_array().unwrap().iter().map(|j|j["label"].as_str().unwrap_or("unknown")).collect::<Vec<_>>();
            let remote=status["peer_work"].as_array().into_iter().flatten().filter_map(|w|w["label"].as_str()).collect::<Vec<_>>();
            let line=format!("{} agents {jobs:?} peers {remote:?} {} {} {} {}",status["view"]["agents"].as_object().unwrap().len(),status["states"],status["gates"],status["blocked"],status["waiting"]);
            if line!=last {println!("{}s {line}",start.elapsed().as_secs());last=line;}
            let v=rt.db.view(&project)?;
            reviews.observe(&peers,services.len(),&v,start.elapsed().as_secs())?;
            if let Some(diagnostics) = &mut diagnosed {
                scheduler_repair::report_failures(rt,&v,diagnostics);
            }
            ensure!(!v.tasks.values().any(|task| task.question.is_some()),
                "the unattended exercise stopped for guidance");
            if own_source && !shown && let Some(t)=v.tasks.values().next(){
                println!("Issue plan requires {} s, {} MiB and {} tokens. Guest limit {} s",t.work.needs.seconds,t.work.needs.ram_mib,t.work.needs.tokens,rt.settings().vm.unwrap().limits.seconds);
                shown=true;
            }
            // Stagger when each reviewer contributes compute. On one machine
            // the isolated nodes cannot see each other's memory reservations.
            // Only availability changes. Each node chooses all of its own work.
            if distributed && ((services.len()==1 && !v.candidates.is_empty())||
                (grouped && services.len()==2 && v.candidates.values().any(|c| c.gate(v.epoch,&v.spec)==Gate::Review))||
                (services.len()==first_reviewer+1 && v.candidates.values().any(|c|!c.reviews.is_empty()))) {
                let index=services.len();
                println!("{}s peer {index} became available",start.elapsed().as_secs());
                services.push(tokio::spawn(peers[index].clone().run()));
            }
            // Leave the fixture unenrolled until all four operators have
            // observed the proposal. A passing proposal is not a Git receipt.
            if let Some(observation) = &observation && proposed.is_none()
                && let Some(c) = v.candidates.values().find(|c| c.gate(v.epoch, &v.spec)==Gate::Approved)
                && observation.proposal(&peers, &v, c)?
            {
                proposed = Some(c.id.clone());
                enroll(rt, &project, &repo, path, true)?;
                if let Some(trial) = &interruption {
                    // Publication enrollment reloads the node's adapters.
                    trial.install(rt)?;
                }
            }
            if let Some(c)=v.candidates.values().find(|c|c.published){
                let forge=rt.test_publisher.get().unwrap();
                forge.verify_result(&v,c)?;
                let profiles = 4 + interruption.as_ref().map_or(0, |_| included_outage::PROFILES);
                ensure!(v.state(&v.tasks[&c.task],now())==State::Completed &&
                    v.agents.len()==profiles && v.tasks.values().filter(|t|t.objective==v.tasks[&c.task].objective).count()==1,
                    "unexpected workforce or task state");
                if own_source {
                    ensure!(matches!(v.origins.get(&v.tasks[&c.task].objective),Some(Origin::Github{issue}) if issue.number==1)
                        && v.intake_count(true)==0 && v.intake_count(false)<=1, "unexpected source or repeated follow-up");
                } else {ensure!(v.tasks.len()==1,"unexpected extra task");}
                let mut proofs=BTreeSet::new();
                for checks in std::iter::once(&c.checks).chain(c.reviews.values().map(|r|&r.reruns)) {
                    let result=checks.iter().find(|s|s.check==v.spec.checks[0].name && s.passed).context("missing independent test result")?;
                    if own_source {
                        let evidence=rt.control(Control::Evidence{project:project.clone(),object:result.proof.clone(),inspect:true}).await?;
                        let stdout=evidence["report"]["stdout"].as_str().context("missing guest output")?;
                        if repair {
                            scheduler_repair::verify_run(stdout)?;
                        } else {
                            let expected=["Detected rounding down","Detected resuming too early","Detected resuming too late","Detected delayed activation"];
                            ensure!(stdout.lines().eq(expected), "incomplete detection across the four mutations");
                        }
                    }
                    ensure!(proofs.insert(&result.proof) && !rt.db.get(&project,&result.proof)?.is_empty(),"repeated or missing proof");
                }
                let decisions: Vec<_> = v.knowledge.iter().filter(|(_,n)| n.links.contains(&c.id)).collect();
                ensure!(decisions.len() == 1 && v.decision_limit(decisions[0].1).is_none()
                    && proofs.iter().all(|proof| decisions[0].1.evidence.contains(*proof))
                    && decisions[0].1.evidence.contains(&c.artifact), "missing integration decision or proof");
                let tree=rt.tree(&v).await?;
                let bytes=tree.reader().read(&format!("{project_source}/{path}")).await?;
                ensure!(forge.oid(&format!("main:{}",forge.path))?==kithrail_project::blob_hash(&bytes),
                    "the signed post-publication snapshot differs from Git");
                if repair {
                    scheduler_repair::verify_tree(&repo,forge,rt,&v,c)?;
                }
                ensure!(git(&repo,&["rev-parse","HEAD"])?==original && git(&repo,&["status","--porcelain"])?.is_empty(),
                    "the input checkout changed");
                if interruption.is_none() {
                    ensure!(status["accounts"].as_object().is_some_and(|a|a.is_empty()),"unexpected account");
                }
                if distributed { verify_consensus(&peers,&v,c,&proofs,first_reviewer).await?; }
                if let Some(trial) = &interruption {
                    trial.verify(rt, &v, c, proofs.len(), &status)?;
                }
                if let Some(observation) = &observation {
                    ensure!(proposed.as_ref() == Some(&c.id), "a different proposal was published");
                    observation.record(&peers,&v,c,Delivery::Integrated)?;
                    observation.finish_farming(rt,&project,c,&proofs).await?;
                }
                println!("Published {} once with {} fresh checks and {} reviewers. Git and the replayed snapshot match.",
                    c.receipts[0].merge,proofs.len(),c.reviews.len());
                break;
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        Ok::<_,anyhow::Error>(())
    }).await;
    for node in &peers {
        node.stop.cancel();
    }
    for service in services {
        service.await??;
    }
    if !matches!(outcome, Ok(Ok(()))) {
        for node in &peers {
            eprintln!("{:?}", node.state.lock().feed);
        }
    }
    outcome??;
    Ok(())
}

async fn verify_consensus(
    peers: &[Arc<Runtime>],
    v: &View,
    c: &Candidate,
    proofs: &BTreeSet<&Id>,
    first_reviewer: usize,
) -> Result<()> {
    let publisher = &peers[0];
    let reviewer_nodes: BTreeSet<_> = c
        .reviews
        .keys()
        .map(|id| v.agents[id].node.clone())
        .collect();
    ensure!(
        reviewer_nodes
            == peers[first_reviewer..]
                .iter()
                .map(|p| p.db.identity().id())
                .collect()
            && c.validator.as_ref() == Some(&peers[1].db.identity().id())
            && c.authors
                .iter()
                .all(|id| v.agents[id].node == publisher.db.identity().id()),
        "roles did not remain on independent devices"
    );
    ensure!(
        publisher
            .state
            .lock()
            .feed
            .iter()
            .any(|m| m.error && m.message.contains("lost the merge response")),
        "publisher did not observe the interrupted response"
    );
    let forge = publisher.test_publisher.get().unwrap();
    let expected = forge.oid(&format!("main:{}", forge.path))?;
    tokio::time::timeout(Duration::from_secs(120), async {
        for receiver in &peers[1..] {
            loop {
                let replica = receiver.db.view(&v.project)?;
                if replica.spec == v.spec
                    && v.origins
                        .iter()
                        .all(|(id, origin)| replica.origins.get(id) == Some(origin))
                    && digest(&replica.knowledge) == digest(&v.knowledge)
                    && replica.candidates.get(&c.id).is_some_and(|r| {
                        r.receipts == c.receipts
                            && digest(&r.reviews) == digest(&c.reviews)
                            && r.checks == c.checks
                            && r.published
                    })
                    && proofs.iter().all(|hash| {
                        receiver
                            .db
                            .get(&v.project, hash)
                            .is_ok_and(|b| !b.is_empty())
                    })
                    && workflow::Inputs::local(&receiver.db, &replica)?
                        .candidate(&replica, &replica.candidates[&c.id])
                {
                    ensure!(
                        replica.state(&replica.tasks[&c.task], now()) == State::Completed,
                        "peer did not complete the task"
                    );
                    let result=receiver.outcome(&v.project,Some(&v.tasks[&c.task].objective),None)?;
                    let report = &result["tasks"][0]["results"][0];
                    let basis = if first_reviewer == 2 { "operators" } else { "agents" };
                    ensure!(result["status"]=="integrated" && result["deployment"]=="unobserved"
                        && report["verified"]==true,
                        "the recovered result must distinguish integration from deployment: {result}");
                    ensure!(report["review_basis"] == basis && report["policy_epoch"] == c.epoch
                        && report["validator"] == json!(c.validator)
                        && report["receipts"] == json!(c.receipts)
                        && report["reviews"].as_array().is_some_and(|votes| {
                            votes.len() == 2 && c.reviews.values().all(|vote| votes.iter().any(|row|
                                row["reviewer"] == vote.reviewer && row["weight"] == vote.weight &&
                                row["approve"] == vote.approve && row["blocking"] == vote.blocking))
                        }), "recovered report differs from the review and merge records");
                    let tree = receiver.tree(&replica).await?;
                    let bytes = tree
                        .reader()
                        .read(&format!("{}/{}", v.spec.repos[0].name, forge.path))
                        .await?;
                    ensure!(
                        kithrail_project::blob_hash(&bytes) == expected,
                        "peer replay differs from Git"
                    );
                    ensure!(
                        receiver.db.allowances()?.is_empty(),
                        "unexpected remote allowance"
                    );
                    break;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("peers did not receive the receipt and evidence automatically")??;
    forge.verify_result(v, c)?;
    println!(
        "All {} peers agree on the validated Git revision, approvals, proof objects and unique merge after losing its response.",
        peers.len()
    );
    Ok(())
}

/// Exercise the next two jobs on the same enrollment. The reviewers only
/// possess the original snapshot and the published chain of changes.
pub(super) async fn finish_incoming_work(
    peers: &[Arc<Runtime>],
    v: &View,
    issue: &Candidate,
) -> Result<()> {
    let owner = &peers[0];
    let project = &v.project;
    let forge = owner.test_publisher.get().unwrap();
    let follow = v
        .origins
        .iter()
        .find_map(|(id, source)| match source {
            Origin::Review { candidate, .. } if candidate == &issue.id => Some(id.clone()),
            _ => None,
        })
        .context("expected a single review follow-up")?;
    let mut base = issue.receipts[0].merge.clone();
    for (expected, contents) in [(2, ANNOTATED), (3, FORMATTED)] {
        let request = if expected == 2 {
            follow.clone()
        } else {
            owner
                .control(Control::Objective {
                    project: project.clone(),
                    title: ROUTE_FORMAT.into(),
                    priority: Priority::Directed,
                    from_baseline: None,
                    goal: None,
                })
                .await?["objective"]
                .as_str()
                .context("missing direct objective")?
                .to_owned()
        };
        let current = loop {
            let current = owner.db.view(project)?;
            if current.publication_order.len() >= expected {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        let latest = &current.candidates[&current.publication_order[expected - 1]];
        forge.verify_latest(&current, latest, expected)?;
        ensure!(
            current.tasks[&latest.task].objective == request
                && latest.receipts[0].base == base
                && latest
                    .reviews
                    .values()
                    .all(|vote| vote.suggestion.is_none())
                && current.origins.len() == 2
                && current.pending_intake().is_empty()
                && current.next_suggestion().is_none(),
            "the published revision, request provenance or suggestion count diverged"
        );
        ensure!(
            forge.command(&["show", "main:src/express.sh"])? == contents.trim_end(),
            "the changes did not build on the preceding acceptance"
        );
        for peer in &peers[1..] {
            peer.sync_one(&owner.peer.as_ref().unwrap().address(project))
                .await?;
            let replica = peer.db.view(project)?;
            ensure!(
                replica.spec == current.spec
                    && replica.publication_order == current.publication_order
                    && replica.origins == current.origins
                    && replica.candidates[&latest.id].receipts == latest.receipts,
                "peer missed a publication"
            );
            let tree = peer.tree(&replica).await?;
            ensure!(
                tree.reader().read("demo/src/express.sh").await? == contents.as_bytes(),
                "snapshot and merged content differ"
            );
        }
        base.clone_from(&latest.receipts[0].merge);
    }
    println!("issue, one reviewer follow-up and a direct request landed in order on three peers");
    Ok(())
}
