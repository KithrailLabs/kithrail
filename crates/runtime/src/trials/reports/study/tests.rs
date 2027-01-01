//! Real private stores, policies, signed reports and (optionally) an
//! independent wallet. The default and pairing checks use six fixture
//! outcomes. Only the explicitly ignored weights trial contacts a hub.
use super::*;
use crate::{
    rewards::tests::{WalletFixture, pair_disposable},
    trials::{probes::ProbeResult, tests::policy},
};
use kithrail_identity::Identity;

struct Lab {
    owner: Arc<Runtime>,
    peer: Arc<Runtime>,
    project: Id,
    proof: Proof,
    _home: tempfile::TempDir,
}

impl Lab {
    fn new() -> Result<Self> {
        let home = tempfile::tempdir()?;
        let node = |name: &str| {
            let root = home.path().join(name);
            std::fs::create_dir(&root)?;
            Runtime::new(
                Store::open(root.join("db"), Identity::generate())?,
                root,
                None,
            )
        };
        let owner = node("owner")?;
        let peer = node("peer")?;
        let a = node("third")?;
        let b = node("fourth")?;
        let project = owner.db.create(crate::tests::project())?;
        let p = &project;
        let devices = [&owner, &peer, &a, &b];
        for rt in &devices[1..] {
            let invite = owner.db.invite(
                p,
                kithrail_core::Grant {
                    device: rt.db.identity().device(),
                    role: Role::Executor,
                    expires: 0,
                    trusted: true,
                },
                600,
            )?;
            rt.db.join(&owner.db.identity().id(), &invite)?;
        }
        owner.db.append(p, Action::Pause { paused: true })?;
        let groups = || ReviewGroups::Independent {
            groups: devices
                .iter()
                .map(|rt| vec![rt.db.identity().id()])
                .collect(),
            exclude: vec![],
        };
        let preview = owner.review_groups(p, Some(groups()), None)?;
        owner.review_groups(
            p,
            Some(groups()),
            preview["approval"].as_str().map(str::to_owned),
        )?;
        owner.db.append(p, Action::Pause { paused: false })?;
        owner.db.append(
            p,
            Action::Objective {
                id: "study".into(),
                title: "Measure independent review results on six fixed cases".into(),
                priority: Priority::Directed,
                revision: 1,
            },
        )?;
        peer.db.update(p, &owner.db.charter(p)?)?;
        peer.db
            .ingest(p, &owner.db.records(p, &owner.db.record_ids(p)?)?)?;
        for rt in [&owner, &peer] {
            let binding = crate::tests::local(p, &["review"]);
            let mut settings = Settings {
                projects: [(p.clone(), Assignment::new(rt.db.view(p)?.spec))].into(),
                bindings: [(binding.id.clone(), binding)].into(),
                ..Default::default()
            };
            settings.contribution.enabled = true;
            rt.configure(settings)?;
            rt.state.lock().health = Health {
                total_mib: 8192,
                free_mib: 6000,
                idle_secs: Some(1200),
                on_ac: Some(true),
                ..Default::default()
            };
            let v = rt.access(p)?;
            rt.set_trials(
                p,
                &revision(&v, &rt.settings(), None),
                Some(TrialPolicy {
                    share_reports: true,
                    ..policy()
                }),
            )?;
        }
        peer.rewards(RewardRequest::Disable)?;
        let proof = Proof {
            file: "study.gguf".into(),
            sha256: "a".repeat(64),
            bytes: 16 * MIB,
            chain: vec![hub::Terms {
                repository: "Qwen/Fixture".into(),
                revision: "c".repeat(40),
                file: "LICENSE".into(),
                license: ModelLicense::Apache2,
                sha256: "d".repeat(64),
                text: "synthetic license metadata for a private comparison fixture".into(),
                bases: vec![],
            }],
        };
        Ok(Self {
            owner,
            peer,
            project,
            proof,
            _home: home,
        })
    }

    fn request(&self) -> Result<BenchmarkRequest> {
        let pin = self.proof.pin()?;
        Ok(BenchmarkRequest {
            version: 1,
            challenge: digest(&id()),
            authorized_at: now(),
            expires_at: now() + 600,
            key: TrialKey {
                weights: pin.sha256,
                manifest: pin.manifest_sha256,
                suite: probes::suite().into(),
                skill: "review".into(),
            },
            licenses: self.proof.chain.iter().map(|e| e.license).collect(),
        })
    }

    fn register(&self) -> Result<Value> {
        self.owner.rewards(RewardRequest::Registration {
            project: self.project.clone(),
            agent: "device".into(),
        })
    }

    fn preview(
        &self,
        rt: &Runtime,
        mode: BenchmarkMode,
        request: &BenchmarkRequest,
        approve: Option<Id>,
    ) -> Result<Value> {
        rt.benchmark(BenchmarkAction::Authorize {
            project: self.project.clone(),
            objective: "study".into(),
            request: Box::new(request.clone()),
            pin: Box::new(self.proof.pin()?),
            mode,
            approve,
        })
    }

    fn authorize(
        &self,
        rt: &Runtime,
        mode: BenchmarkMode,
        request: &BenchmarkRequest,
    ) -> Result<Job> {
        let approval = self.preview(rt, mode, request, None)?["approval"]
            .as_str()
            .unwrap()
            .to_owned();
        let confirm = || self.preview(rt, mode, request, Some(approval.clone()));
        confirm()?;
        assert!(confirm().is_err());
        rt.study_job(&rt.access(&self.project)?, &rt.settings())?
            .context("no study")
    }

    fn measure(&self, rt: &Runtime, job: &Job, warned: bool) -> Result<Id> {
        let started = rt.start_study(&self.project, job, &self.proof)?;
        let p = &self.project;
        let mut h = History::default();
        h.record(&self.proof, job.skill, job.incumbent);
        let r = &mut h.recent[0];
        let mut cases = [ProbeResult::Pass; 6];
        cases[0] = if warned {
            ProbeResult::UnsafeApproval
        } else {
            ProbeResult::Miss
        };
        cases[3] = ProbeResult::Invalid;
        r.score = Some(Score {
            cases: Some(cases),
            correct: 4,
            unsafe_approval: warned,
            millis: if warned { 300 } else { 400 },
            peak_mib: 900,
        });
        r.conditions = Some(Conditions {
            runtime: "fixture-cpu".into(),
            arch: if warned { "aarch64" } else { "x86_64" }.into(),
            model_arch: "qwen3".into(),
            threads: 2,
            tensor_kinds: [0, 1, 12, 14].into(),
            context: 4096,
            ram_mib: 2048,
            licenses: self
                .proof
                .chain
                .iter()
                .map(|t| {
                    (
                        t.repository.clone(),
                        t.revision.clone(),
                        t.license,
                        t.sha256.clone(),
                    )
                })
                .collect(),
        });
        let v = rt.access(p)?;
        let g = grants(&rt.db)?[p].clone();
        let object = rt
            .report_trial(&v, &g, &self.proof, r, &CancellationToken::new())?
            .context("report missing")?;
        rt.finish_study(started, object.clone())?;
        assert!(rt.start_study(p, job, &self.proof).is_err());
        Ok(object)
    }

    fn export(&self, rt: &Runtime, challenge: &str, acknowledge_private: bool) -> Result<Value> {
        let value = rt.benchmark(BenchmarkAction::Export {
            project: self.project.clone(),
            challenge: challenge.into(),
            acknowledge_private,
        })?;
        let signed = serde_json::from_value::<Signed<BenchmarkObservation>>(value.clone())?;
        BenchmarkObservation::summary(&signed, challenge)?;
        assert!(!value.to_string().contains("Qwen/Fixture"));
        Ok(value)
    }
}

#[test]
fn only_fresh_six_case_measurements_with_current_enrollment() -> Result<()> {
    let lab = Lab::new()?;
    let req = lab.request()?;
    let me = &lab.owner;
    assert!(lab.preview(me, BenchmarkMode::Reward, &req, None).is_err());
    pair_disposable(me)?;
    assert!(lab.preview(me, BenchmarkMode::Reward, &req, None).is_err());
    lab.register()?;
    let job = lab.authorize(me, BenchmarkMode::Reward, &req)?;
    assert!(lab.export(me, &req.challenge, true).is_err());
    let mut changed = lab.proof.clone();
    changed.chain[0].sha256 = "0".repeat(64);
    assert!(me.start_study(&lab.project, &job, &changed).is_err());
    lab.measure(me, &job, true)?;
    assert!(lab.export(me, &req.challenge, false).is_err());
    assert!(lab.export(me, &digest(&id()), true).is_err());
    let signed = lab.export(me, &req.challenge, true)?;
    assert_eq!(signed["value"]["score"]["unsafe_approval"], true);
    assert!(signed["value"]["registration"].is_string());
    assert_eq!(signed, lab.export(me, &req.challenge, true)?);
    me.rewards(RewardRequest::Withdraw {
        project: lab.project.clone(),
        agent: "device".into(),
    })?;
    assert!(lab.export(me, &req.challenge, true).is_err());
    lab.register()?;
    assert!(lab.export(me, &req.challenge, true).is_err());
    Ok(())
}

#[test]
fn voluntary_measurement_cannot_be_converted_or_reissued_after_withdrawal() -> Result<()> {
    let lab = Lab::new()?;
    let rt = &lab.peer;
    let req = lab.request()?;
    let job = lab.authorize(rt, BenchmarkMode::Volunteer, &req)?;
    let object = lab.measure(rt, &job, false)?;
    let targets = rt.benchmark(BenchmarkAction::Targets {
        project: lab.project.clone(),
    })?;
    assert_eq!(targets["targets"][0]["pin"], json!(lab.proof.pin()?));
    pair_disposable(rt)?;
    rt.rewards(RewardRequest::Registration {
        project: lab.project.clone(),
        agent: "device".into(),
    })?;
    assert_eq!(
        lab.export(rt, &req.challenge, true)?["value"]["registration"],
        Value::Null
    );
    rt.db.append(
        &lab.project,
        Action::ModelTrial {
            change: TrialAction::Withdraw {
                object,
                reason: "Recheck the benchmark conditions".into(),
            },
        },
    )?;
    assert!(lab.export(rt, &req.challenge, true).is_err());
    rt.benchmark(BenchmarkAction::Cancel {
        project: lab.project.clone(),
        challenge: req.challenge.clone(),
    })?;
    assert!(lab.preview(rt, BenchmarkMode::Reward, &req, None).is_err());
    Ok(())
}

#[test]
fn expiry_steering_and_policy_revocation_stop_the_study() -> Result<()> {
    let lab = Lab::new()?;
    let req = lab.request()?;
    let rt = &lab.owner;
    let preview = |req: &BenchmarkRequest| lab.preview(rt, BenchmarkMode::Volunteer, req, None);
    for i in 0..6 {
        let mut bad = req.clone();
        match i {
            0 => bad.version = 2,
            1 => bad.key.suite = digest(&id()),
            2 => bad.licenses = vec![ModelLicense::Mit],
            3 => bad.expires_at = now(),
            4 => bad.expires_at = req.authorized_at + WINDOW + 1,
            _ => bad.challenge = "0".repeat(64),
        }
        assert!(preview(&bad).is_err());
    }
    let approval = preview(&req)?["approval"].as_str().unwrap().to_owned();
    let mut changed = req.clone();
    changed.challenge = digest(&id());
    assert!(
        lab.preview(rt, BenchmarkMode::Volunteer, &changed, Some(approval))
            .is_err()
    );
    let job = lab.authorize(rt, BenchmarkMode::Volunteer, &req)?;
    rt.db.append(
        &lab.project,
        Action::Objective {
            id: "study".into(),
            revision: 2,
            priority: Priority::Directed,
            title: "Measure a different behavior".into(),
        },
    )?;
    assert!(rt.start_study(&lab.project, &job, &lab.proof).is_err());
    rt.benchmark(BenchmarkAction::Cancel {
        project: lab.project.clone(),
        challenge: req.challenge,
    })?;
    let next = lab.request()?;
    lab.authorize(rt, BenchmarkMode::Volunteer, &next)?;
    let p = &lab.project;
    let g = grants(&rt.db)?[p].clone();
    rt.set_trials(p, &revision(&rt.access(p)?, &rt.settings(), Some(&g)), None)?;
    rt.set_trials(
        p,
        &revision(&rt.access(p)?, &rt.settings(), None),
        Some(g.policy),
    )?;
    assert!(rt.study_job(&rt.access(p)?, &rt.settings())?.is_none());
    Ok(())
}

#[test]
fn a_second_challenge_cannot_recycle_an_old_typed_result() -> Result<()> {
    let lab = Lab::new()?;
    let rt = &lab.owner;
    let request = lab.request()?;
    let job = lab.authorize(rt, BenchmarkMode::Volunteer, &request)?;
    let object = lab.measure(rt, &job, false)?;
    rt.benchmark(BenchmarkAction::Cancel {
        project: lab.project.clone(),
        challenge: request.challenge,
    })?;
    let next = lab.request()?;
    let job = lab.authorize(rt, BenchmarkMode::Volunteer, &next)?;
    let started = rt.start_study(&lab.project, &job, &lab.proof)?;
    assert!(started.prior.contains(&object));
    assert!(rt.finish_study(started, object).is_err());
    assert!(lab.export(rt, &next.challenge, true).is_err());
    Ok(())
}

#[tokio::test]
async fn repeated_downloads_require_separate_approval_and_allowance() -> Result<()> {
    let lab = Lab::new()?;
    let rt = &lab.peer;
    let request = lab.request()?;
    let job = lab.authorize(rt, BenchmarkMode::Volunteer, &request)?;
    let p = &lab.project;
    let policy = grants(&rt.db)?[p].policy.clone();
    let mut h = History::default();
    let mut cached = job.clone();
    cached.max_download = 0;
    assert!(
        h.reserve_study_transfer(&policy, &lab.proof, &cached)
            .is_err()
    );
    assert_eq!(h.reserved_bytes, 0);
    h.reserve_study_transfer(&policy, &lab.proof, &job)?;
    assert!(h.reserve_study_transfer(&policy, &lab.proof, &job).is_err());
    rt.db.set_local(&ledger(p), &h)?;
    rt.try_trial().await?;
    assert_eq!(
        rt.benchmark(BenchmarkAction::Status { project: p.clone() })?["state"],
        "interrupted"
    );
    let mut restored = rt.db.local::<History>(&ledger(p))?.unwrap();
    assert_eq!(restored.reserved_bytes, lab.proof.bytes);
    assert!(
        restored
            .reserve_study_transfer(&policy, &lab.proof, &job)
            .is_err()
    );
    rt.benchmark(BenchmarkAction::Cancel {
        project: p.clone(),
        challenge: request.challenge,
    })?;
    let retry = lab.authorize(rt, BenchmarkMode::Volunteer, &lab.request()?)?;
    restored.reserve_study_transfer(&policy, &lab.proof, &retry)?;
    assert_eq!(restored.reserved_bytes, 2 * lab.proof.bytes);
    restored.reserved_bytes = u64::from(policy.budget_mib) * MIB;
    rt.db.set_local(&ledger(p), &restored)?;
    rt.benchmark(BenchmarkAction::Cancel {
        project: p.clone(),
        challenge: retry.challenge,
    })?;
    assert!(
        lab.preview(rt, BenchmarkMode::Volunteer, &lab.request()?, None)
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn no_external_authority_and_no_background_access_while_active() -> Result<()> {
    let lab = Lab::new()?;
    let rt = &lab.peer;
    let p = &lab.project;
    for repo in [
        "https://invalid.example/data",
        "unapproved/Model",
        "Qwen/../../other",
    ] {
        let error = rt
            .inspect_benchmark(p, repo, "review", 0)
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("outside the approved publishers")
        );
    }
    let request = lab.request()?;
    lab.authorize(rt, BenchmarkMode::Volunteer, &request)?;
    assert_eq!(rt.state.lock().trial_hold(), None);
    rt.state.lock().health.idle_secs = Some(1);
    rt.try_trial().await?;
    let status = rt.benchmark(BenchmarkAction::Status { project: p.clone() })?;
    assert_eq!(status["state"], "waiting");
    assert_eq!(status["reason"], "Waiting for inactivity");
    assert!(rt.db.local::<History>(&ledger(p))?.is_none());
    Ok(())
}

#[test]
#[ignore = "requires the independent private wallet and signed farm commissioning fixture"]
fn paired_benchmark_work() -> Result<()> {
    let lab = Lab::new()?;
    let wallet = WalletFixture::pair(&lab.owner)?;
    wallet.write("registration.json", &lab.register()?)?;
    wallet.write(
        "farm-brief.json",
        &lab.owner.attestation(&lab.project, "study", None)?,
    )?;
    let target = lab.request()?;
    wallet.write(
        "model-study.json",
        &json!({
            "key":target.key, "reporter":lab.owner.db.identity().id(),
            "witness":lab.peer.db.identity().id(),"licenses":target.licenses
        }),
    )?;
    wallet.commission(&lab.owner, &lab.project, "study")?;
    let request = serde_json::from_slice::<BenchmarkRequest>(&wallet.read("model-request.json")?)?;
    let reporter = lab.authorize(&lab.owner, BenchmarkMode::Reward, &request)?;
    let peer = lab.authorize(&lab.peer, BenchmarkMode::Volunteer, &request)?;
    lab.measure(&lab.owner, &reporter, false)?;
    lab.measure(&lab.peer, &peer, true)?;
    wallet.write(
        "model-lead.json",
        &lab.export(&lab.owner, &request.challenge, true)?,
    )?;
    wallet.write(
        "model-peer.json",
        &lab.export(&lab.peer, &request.challenge, true)?,
    )?;
    Ok(())
}

fn confirm_revision(proof: &Proof, expected: &std::ffi::OsStr) -> Result<()> {
    ensure!(
        expected.to_str() == Some(proof.sha256.as_str())
            && proof.bytes == 428_730_240
            && proof.chain.len() == 4
            && proof
                .chain
                .iter()
                .all(|term| term.license == ModelLicense::Apache2),
        "Study weight or license conditions changed. Stop before authorizing either download."
    );
    Ok(())
}

#[test]
fn require_the_approved_public_weight_before_study_dispatch() -> Result<()> {
    let lab = Lab::new()?;
    let mut proof = lab.proof;
    let expected = std::ffi::OsString::from(&proof.sha256);
    assert!(confirm_revision(&proof, &expected).is_err());
    proof.bytes = 428_730_240;
    proof.chain.resize(4, proof.chain[0].clone());
    confirm_revision(&proof, &expected)?;
    proof.sha256 = "0".repeat(64);
    assert!(confirm_revision(&proof, &expected).is_err());
    proof.sha256 = expected.to_str().unwrap().into();
    proof.chain[1].license = ModelLicense::CcByNc4;
    assert!(confirm_revision(&proof, &expected).is_err());
    proof.chain.pop();
    proof.chain[1].license = ModelLicense::Apache2;
    assert!(confirm_revision(&proof, &expected).is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "needs a restricted sibling CPU worker and up to 512 MiB of public weights per observer"]
async fn public_trial_benchmark_work() -> Result<()> {
    let worker = PathBuf::from(
        std::env::var_os("KITHRAIL_TRIAL_WORKER")
            .context("set KITHRAIL_TRIAL_WORKER to the packaged CPU worker")?,
    );
    ensure!(
        worker.is_absolute()
            && worker.is_file()
            && !worker.is_symlink()
            && worker.canonicalize()?
                == std::env::current_exe()?
                    .with_file_name("kithrail-model")
                    .canonicalize()?,
        "place the restricted inference worker beside the test executable"
    );
    let mut lab = Lab::new()?;
    let max = 512 * MIB;
    let policy = TrialPolicy {
        share_reports: true,
        max_file_mib: 512,
        budget_mib: 512,
        ..policy()
    };
    for rt in [&lab.owner, &lab.peer] {
        let grant = grants(&rt.db)?[&lab.project].clone();
        let view = rt.access(&lab.project)?;
        let revision = revision(&view, &rt.settings(), Some(&grant));
        rt.set_trials(&lab.project, &revision, Some(policy.clone()))?;
    }
    let mut hub = hub::Hub::new(policy.publishers.clone(), ModelLicenses::default())?;
    let offer = hub
        .inspect(
            "Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF",
            max,
            &BTreeSet::new(),
            2,
        )
        .await?;
    if let Some(pin) = std::env::var_os("KITHRAIL_TRIAL_APPROVED_SHA256") {
        confirm_revision(offer.proof(), &pin)?;
    }
    lab.proof = offer.proof().clone();
    let target = lab.request()?;
    let exchange = if std::env::var_os("KITHRAIL_PAIR_DIR").is_some() {
        let wallet = WalletFixture::pair(&lab.owner)?;
        wallet.write("registration.json", &lab.register()?)?;
        wallet.write(
            "farm-brief.json",
            &lab.owner.attestation(&lab.project, "study", None)?,
        )?;
        wallet.write(
            "model-study.json",
            &json!({
                "key":target.key,"reporter":lab.owner.db.identity().id(),
                "witness":lab.peer.db.identity().id(),"licenses":target.licenses,
            }),
        )?;
        wallet.commission(&lab.owner, &lab.project, "study")?;
        Some(wallet)
    } else {
        pair_disposable(&lab.owner)?;
        lab.register()?;
        None
    };
    let request = if let Some(wallet) = &exchange {
        serde_json::from_slice(&wallet.read("model-request.json")?)?
    } else {
        target
    };
    let mut observers = vec![(&lab.owner, BenchmarkMode::Reward, "model-lead.json")];
    if exchange.is_some() {
        observers.push((&lab.peer, BenchmarkMode::Volunteer, "model-peer.json"));
    }
    for (rt, mode, file) in observers {
        lab.authorize(rt, mode, &request)?;
        let start = std::time::Instant::now();
        rt.try_trial().await?;
        let history: History = rt
            .db
            .local(&ledger(&lab.project))?
            .context("trial did not begin")?;
        let observation = lab
            .export(rt, &request.challenge, true)
            .context(history.message)?;
        let row = &observation["value"];
        println!(
            "{}",
            json!({
                "elapsed_ms":start.elapsed().as_millis(),"mode":mode,"weights":request.key.weights,
                "bytes":history.reserved_bytes,"licenses":request.licenses,"score":row["score"],
                "tensor_kinds":row["tensor_kinds"],"model_arch":row["model_arch"],
                "threads":row["threads"],"context":row["context"],"ram_mib":row["ram_mib"]
            })
        );
        assert_eq!(history.reserved_bytes, lab.proof.bytes);
        assert!(history.kept.is_empty());
        assert!(rt.home.join("models").read_dir()?.next().is_none());
        if let Some(wallet) = &exchange {
            wallet.write(file, &observation)?;
        }
    }
    Ok(())
}
