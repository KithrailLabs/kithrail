use super::*;
use crate::tests::local;
use kithrail_identity::Identity;
use std::path::Path;

mod completion;
mod headless;
mod holds;
mod planning;
pub(super) mod rotation;
mod supervised;

struct Example {
    _reviewers: Vec<Store>,
    wallet: Option<rewards::tests::WalletFixture>,
    _dir: tempfile::TempDir,
    rt: Arc<Runtime>,
    project: Id,
    agent: Id,
    task: Id,
    view: View,
    mode: Mode,
    review_vote: Option<bool>,
}
pub(super) fn health() -> Health {
    Health {
        cores: 8,
        total_mib: 32768,
        free_mib: 24000,
        idle_secs: Some(1800),
        on_ac: Some(true),
        temperature: Some(38),
        gpu_pct: Some(0),
        ..Health::default()
    }
}
impl Example {
    fn setup(signer: &str) -> Result<Self> {
        Self::mode(signer, Mode::Reward)
    }
    fn mode(signer: &str, mode: Mode) -> Result<Self> {
        Self::build(signer, mode, None, false)
    }
    fn build(signer: &str, mode: Mode, external: Option<&Path>, independent: bool) -> Result<Self> {
        Self::build_for(signer, mode, external, independent, None)
    }
    fn build_for(
        signer: &str,
        mode: Mode,
        external: Option<&Path>,
        independent: bool,
        review_vote: Option<bool>,
    ) -> Result<Self> {
        ensure!(review_vote.is_none() || independent && mode == Mode::Funded);
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("profile"), Identity::generate())?;
        let spec = ProjectSpec::observe("Guide", "Document sorting.");
        let project = db.create(spec.clone())?;
        let rt = Runtime::new(db.clone(), dir.path().to_path_buf(), None)?;
        let reviewers = if independent {
            // A split on the first two votes needs a third independent reviewer.
            let count = if review_vote.is_some() { 4 } else { 3 };
            rewards::tests::enroll_reviewers(&rt, dir.path(), &project, count)?
        } else {
            vec![]
        };
        let binding = local(&project, &["draft", "review"]);
        let assignment = Assignment::new(spec);
        rt.configure(Settings {
            projects: Map::from([(project.clone(), assignment.clone())]),
            bindings: Map::from([(binding.id.clone(), binding.clone())]),
            contribution: Contribution {
                enabled: true,
                ..Contribution::default()
            },
            ..Settings::default()
        })?;
        let profile = prompts::connection_profile(&prompts::sample_profile("Testing").to_string())?;
        let actor = prompts::agent(&assignment.scoped(&binding), &db.identity().id(), profile)?;
        let agent = actor.id();
        db.append(&project, Action::Profile { agent: actor })?;
        db.append(
            &project,
            Action::Objective {
                id: "goal".into(),
                title: "Improve stable sorting notes".into(),
                priority: Priority::Directed,
                revision: 1,
            },
        )?;
        db.append(
            &project,
            Action::Plan {
                objective: "goal".into(),
                revision: 1,
                tasks: vec![Work {
                    key: "guide".into(),
                    domain: "docs".into(),
                    title: "Document tied results".into(),
                    criteria: vec!["Keep query order".into()],
                    depends: vec![],
                    risk: Risk::Routine,
                    needs: Default::default(),
                }],
            },
        )?;
        let task = task_id("goal", 1, "guide");
        let view = db.view(&project)?;
        for peer in &reviewers {
            peer.ingest(&project, &db.records(&project, &db.record_ids(&project)?)?)?;
            assert_eq!(peer.view(&project)?.objectives["goal"].revision, 1);
        }
        rt.pressure(health());
        rt.farm_request(Request::Authorize {
            project: project.clone(),
            signer: signer.to_owned(),
            hours: 2,
            mode,
        })?;
        let mut example = Self {
            _reviewers: reviewers,
            wallet: None,
            _dir: dir,
            rt,
            project,
            agent,
            task,
            view,
            mode,
            review_vote,
        };
        if matches!(mode, Mode::Personal | Mode::Volunteer) {
            assert_eq!(example.rt.reward_status()?["state"], "unanswered");
            example.inspect()?;
            return Ok(example);
        }
        assert!(example.inspect().is_err());
        let wallet = if let Some(path) = external {
            Some(rewards::tests::WalletFixture::pair_in(
                &example.rt,
                path.into(),
            )?)
        } else {
            rewards::tests::pair_disposable(&example.rt)?;
            None
        };
        assert!(example.inspect().is_err());
        let registration = example.rt.rewards(RewardRequest::Registration {
            project: example.project.clone(),
            agent: example.agent.clone(),
        })?;
        if let Some(wallet) = wallet {
            wallet.write("registration.json", &registration)?;
            example.wallet = Some(wallet);
        }
        Ok(example)
    }
    fn inspect(&self) -> Result<Value> {
        self.rt.farm_request(self.inspection(false))
    }
    fn replace_funded_grant(&self, signer: &str) -> Result<(Value, Vec<u8>)> {
        ensure!(self.mode == Mode::Funded, "expected a funded profile");
        let first = self.inspect()?;
        self.rt.farm_request(Request::Revoke {
            project: self.project.clone(),
        })?;
        assert!(self.inspect().is_err());
        let pin = |approval| {
            self.rt.farm_request(Request::Pin {
                choice: Choice {
                    project: self.project.clone(),
                    signer: signer.into(),
                    mode: Mode::Funded,
                    hours: 2,
                    watch: false,
                },
                approval,
            })
        };
        let preview = pin(None)?;
        let approval = preview["approval"].as_str().context("missing approval")?;
        pin(Some(approval.into()))?;
        let record: FarmBinding =
            serde_json::from_value(self.rt.farm_request(self.inspection(true))?)?;
        let (inspect, bytes) =
            record.checked_parts(&self.rt.db.identity().id(), &self.inspection(true))?;
        assert_eq!(inspect, self.inspect()?);
        assert_ne!(first["scope"], inspect["scope"]);
        let mut changed = first;
        changed["scope"] = inspect["scope"].clone();
        assert_eq!(changed, inspect);
        Ok((inspect, bytes))
    }
    fn inspection(&self, binding: bool) -> Request {
        self.request(binding, false)
    }
    fn kind(&self) -> Kind {
        if self.review_vote.is_some() {
            Kind::Review
        } else {
            Kind::Implement
        }
    }
    fn request(&self, binding: bool, objective_witness: bool) -> Request {
        self.export_request(binding, objective_witness, false)
    }
    fn export_request(
        &self,
        binding: bool,
        objective_witness: bool,
        guided_delivery: bool,
    ) -> Request {
        Request::Inspect {
            project: self.project.clone(),
            objective: "goal".into(),
            agent: self.agent.clone(),
            kind: self.kind(),
            mode: self.mode,
            binding,
            objective_witness,
            guided_delivery,
        }
    }
    fn lease(&self, scheduler: &Identity, seconds: u64) -> Result<Signed<Permit>> {
        let mut raw = self.inspect()?;
        raw["issued_at"] = json!(now());
        raw["expires_at"] = json!(now() + seconds);
        raw["nonce"] = json!(digest(&id()));
        Ok(scheduler.sign(DOMAIN, serde_json::from_value(raw)?))
    }
    fn job(&self) -> Job {
        Job {
            key: id(),
            project: self.project.clone(),
            agent: Some(self.agent.clone()),
            task: Some(self.task.clone()),
            spec: digest(&self.view.spec),
            epoch: self.view.epoch,
            start: now(),
            op: Operation::Implement {
                attempt: "one".into(),
                score: 80,
            },
            token: CancellationToken::new(),
            provider: Some(self.rt.state.lock().adapters["local"].clone()),
        }
    }
    fn submit(&self, permit: &Signed<Permit>) -> Result<Value> {
        self.rt.farm_request(Request::Submit {
            permit: Box::new(permit.clone()),
        })
    }
    fn exercise(
        &self,
        permit: &Signed<Permit>,
        wait_for_stop: Option<&Path>,
        inbox: Option<&Path>,
    ) -> Result<Value> {
        let mut corrupt = permit.clone();
        corrupt.value.nonce = digest(&id());
        assert!(self.submit(&corrupt).is_err());
        let job = self.job();
        let accepted = if let Some(dir) = inbox {
            supervised::deliver(
                self,
                dir,
                &format!("{}.lease.json", permit.value.nonce),
                &serde_json::to_vec(permit)?,
            )?
        } else {
            self.submit(permit)?
        };
        assert_eq!(accepted["id"], permit.value.nonce);
        assert!(self.submit(permit).is_err());
        {
            let mut state = self.rt.state.lock();
            assert!(state.farm.accepts(&self.view, &job));
            assert_eq!(
                state.farm.excludes_issuance(&self.view, &job),
                self.mode != Mode::Reward
            );
            self.rt.check_farm_job(&state, &self.view, &job)?;
            let mut wrong = job.clone();
            wrong.op = Operation::Review {
                candidate: digest(&id()),
            };
            assert!(!state.farm.accepts(&self.view, &wrong));
            wrong = job.clone();
            wrong.agent = Some(digest(&id()));
            assert!(!state.farm.accepts(&self.view, &wrong));
            state.jobs.insert(job.key.clone(), job.clone());
        }
        if let Some(dir) = wait_for_stop {
            ensure!(
                matches!(self.mode, Mode::Reward | Mode::Funded)
                    || (self.mode == Mode::Volunteer
                        && self.rt.settings().contribution.headless
                        && inbox.is_some()),
                "expected a paid assignment or the sessionless volunteer fixture"
            );
            ensure!(valid_hash(&permit.value.nonce), "expected a permit ID");
            let marker = format!("{}.stop", permit.value.nonce);
            ensure!(
                !dir.join(&marker).try_exists()?,
                "stop predates the assignment"
            );
            kithrail_store::save_private(
                &dir.join("accepted.json"),
                serde_json::to_vec(&json!({"id":permit.value.nonce}))?.as_slice(),
            )?;
            if self.mode == Mode::Volunteer {
                headless::export(self, inbox, dir, true)?;
            }
            let started = Instant::now();
            while !dir.join(&marker).try_exists()? {
                ensure!(
                    started.elapsed() < Duration::from_secs(6),
                    "no stop received"
                );
                std::thread::sleep(Duration::from_millis(30));
            }
            ensure!(
                private_file(dir, &marker)?.is_empty(),
                "expected an empty stop"
            );
            ensure!(
                now() < permit.value.expires_at,
                "assignment expired before stop"
            );
            assert!(!job.token.is_cancelled());
        }
        let stopped = if let Some(dir) = inbox {
            supervised::deliver(self, dir, &format!("{}.stop", permit.value.nonce), &[])?
        } else {
            self.rt.farm_request(Request::Stop {
                id: permit.value.nonce.clone(),
            })?
        };
        assert!(job.token.is_cancelled());
        self.rt.state.lock().jobs.clear();
        assert!(self.submit(permit).is_err());
        assert!(!self.rt.state.lock().farm.accepts(&self.view, &job));
        assert!(!Queue::load(&self.rt.db)?.accepts(&self.view, &job));
        let status = self.rt.farm_request(Request::Status)?;
        let revision = status["holds"][0]["expected"]
            .as_str()
            .context("missing release revision")?;
        let release = |acknowledge_unpaid| {
            self.rt.farm_request(Request::Release {
                project: self.project.clone(),
                objective: "goal".into(),
                expected: revision.into(),
                acknowledge_unpaid,
            })
        };
        assert!(release(false).is_err());
        release(true)?;
        assert!(self.rt.state.lock().farm.accepts(&self.view, &job));
        Ok(json!({"accepted":accepted,"stopped":stopped,"cancelled":true,"replay_rejected":true}))
    }
}

#[test]
fn independent_reward_assignment_witness_binds_the_exact_authorized_brief() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::build(&scheduler.id(), Mode::Reward, None, true)?;
    let owner = &case.rt.db;
    let device = owner.identity().id();
    let brief: Signed<ObjectiveObservation> =
        serde_json::from_value(case.rt.attestation(&case.project, "goal", None)?)?;
    brief.verify(ATTESTATION_DOMAIN, &device)?;
    assert_eq!(brief.value.brief.operators.len(), 4);
    let expected = digest(&brief.value.brief);
    let original = case.rt.farm_request(case.request(true, true))?;
    let check = |value: Value| -> Result<()> {
        let record: FarmBinding = serde_json::from_value(value)?;
        let export = record.checked_export(&device, &case.request(true, true))?;
        assert_eq!(case.inspect()?, export.inspect);
        let private: Value = serde_json::from_slice(&export.binding)?;
        assert!(private.get("objective_witness").is_none());
        let proof: Value = serde_json::from_slice(
            &export
                .objective_witness
                .context("missing objective witness")?,
        )?;
        assert_eq!(proof["value"]["brief"], expected);
        for key in [
            "device",
            "registration",
            "inspect",
            "issued_at",
            "expires_at",
        ] {
            assert_eq!(proof["value"][key], private["assignment"]["value"][key]);
        }
        assert!(!proof.to_string().contains("sorting"));
        assert!(
            record
                .checked_export(&device, &case.inspection(true))
                .is_err()
        );
        Ok(())
    };
    check(original.clone())?;
    for field in ["brief", "registration", "device", "inspect"] {
        let mut amended = original.clone();
        amended["objective_witness"]["value"][field] = json!(digest(&id()));
        assert!(check(amended).is_err());
    }
    let mut missing = original.clone();
    missing.as_object_mut().unwrap().remove("objective_witness");
    assert!(check(missing).is_err());
    let mut swapped = original;
    swapped["objective_witness"]["signature"] =
        swapped["binding"]["assignment"]["signature"].clone();
    assert!(check(swapped).is_err());
    let lease = case.lease(&scheduler, 60)?;
    let peer = case._reviewers[0].identity().id();
    owner.revoke(&case.project, &peer)?;
    assert!(case.rt.farm_request(case.request(true, true)).is_err());
    assert!(case.submit(&lease).is_err());
    Ok(())
}

#[test]
fn voluntary_funded_review_or_unrostered_work_cannot_request_an_objective_witness() -> Result<()> {
    let scheduler = Identity::generate();
    for mode in [Mode::Personal, Mode::Volunteer, Mode::Funded, Mode::Reward] {
        let case = Example::mode(&scheduler.id(), mode)?;
        assert!(case.rt.farm_request(case.request(false, true)).is_err());
        assert!(case.rt.farm_request(case.request(true, true)).is_err());
        let mut request = case.request(true, true);
        if let Request::Inspect { kind, .. } = &mut request {
            *kind = Kind::Review;
        }
        assert!(case.rt.farm_request(request).is_err());
        let ordinary = serde_json::to_value(case.inspection(false))?;
        assert!(ordinary.get("objective_witness").is_none());
        case.inspect()?;
    }
    Ok(())
}

#[test]
fn guided_funding_checks_the_plan_before_exporting_a_signed_binding() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::build(&scheduler.id(), Mode::Funded, None, true)?;
    let rt = &case.rt;
    let device = rt.db.identity().id();
    let project = &case.project;
    let before = rt.farm_request(Request::Status)?;
    let request = || case.export_request(true, false, true);
    let guided = || rt.farm_request(request());
    let response = guided()?;
    assert!(response.get("objective_witness").is_none());
    let signed: FarmBinding = serde_json::from_value(response)?;
    let (inspect, recipient) = signed.checked_parts(&device, &request())?;
    assert_eq!(inspect, case.inspect()?);
    assert!(inspect.get("guided_delivery").is_none());
    let private: Value = serde_json::from_slice(&recipient)?;
    let typed: Inspection = serde_json::from_value(inspect.clone())?;
    assert_eq!(private["assignment"]["value"]["inspect"], digest(&typed));
    assert!(
        rt.farm_request(case.export_request(false, false, true))
            .is_err()
    );
    assert!(
        rt.farm_request(case.export_request(true, true, true))
            .is_err()
    );

    rt.db.append(
        project,
        Action::Question {
            task: case.task.clone(),
            round: 0,
            text: "Which query order?".into(),
        },
    )?;
    assert!(guided().unwrap_err().to_string().contains("blocked"));
    let replan = |revision, tasks| -> Result<()> {
        rt.db.append(
            project,
            Action::Objective {
                id: "goal".into(),
                revision,
                priority: Priority::Directed,
                title: "Explain the sorting options".into(),
            },
        )?;
        rt.db.append(
            project,
            Action::Plan {
                objective: "goal".into(),
                revision,
                tasks,
            },
        )?;
        Ok(())
    };
    let first = case.view.tasks[&case.task].work.clone();
    let mut second = first.clone();
    second.key = "example".into();
    second.title = "Describe an example".into();
    replan(2, vec![first.clone(), second])?;
    let multi = || {
        assert!(
            guided()
                .unwrap_err()
                .to_string()
                .contains("exactly one task")
        )
    };
    multi();
    rt.db.append(
        project,
        Action::Cancel {
            task: task_id("goal", 2, "example"),
            round: 0,
        },
    )?;
    // The cancelled task still prevents an objective-wide attestation.
    multi();
    let separate: FarmBinding = serde_json::from_value(rt.farm_request(case.inspection(true))?)?;
    separate.checked_parts(&device, &case.inspection(true))?;
    replan(3, vec![first])?;
    let updated: FarmBinding = serde_json::from_value(guided()?)?;
    let (current, _) = updated.checked_parts(&device, &request())?;
    assert_ne!(current["scope"], inspect["scope"]);
    assert_eq!(before, rt.farm_request(Request::Status)?);
    Ok(())
}

#[test]
fn guided_funding_requires_registered_independent_operators() -> Result<()> {
    let scheduler = Identity::generate();
    for mode in [Mode::Reward, Mode::Funded] {
        let case = Example::mode(&scheduler.id(), mode)?;
        let old = serde_json::to_value(case.inspection(true))?;
        assert!(old.get("guided_delivery").is_none());
        let request: Request = serde_json::from_value(old)?;
        case.rt.farm_request(request)?;
        let denied = case
            .rt
            .farm_request(case.export_request(true, false, true))
            .unwrap_err();
        assert!(denied.to_string().contains(if mode == Mode::Reward {
            "guided delivery requires a funded"
        } else {
            "independent operator groups"
        }));
    }
    // The roster has seats for a routine panel only.
    let case = Example::build(&scheduler.id(), Mode::Funded, None, true)?;
    let mut work = case.view.tasks[&case.task].work.clone();
    work.risk = Risk::High;
    case.rt.db.append(
        &case.project,
        Action::Objective {
            id: "goal".into(),
            revision: 2,
            priority: Priority::Directed,
            title: "Document storage migration".into(),
        },
    )?;
    case.rt.db.append(
        &case.project,
        Action::Plan {
            objective: "goal".into(),
            revision: 2,
            tasks: vec![work],
        },
    )?;
    let denied = case
        .rt
        .farm_request(case.export_request(true, false, true))
        .unwrap_err();
    assert!(
        denied
            .to_string()
            .contains("five independent operator groups")
    );
    Ok(())
}

#[test]
fn payment_exports_bind_the_inspected_mode_to_the_original_recipient() -> Result<()> {
    let signer = Identity::generate();
    for mode in [Mode::Personal, Mode::Volunteer, Mode::Reward, Mode::Funded] {
        let case = Example::mode(&signer.id(), mode)?;
        let ordinary = case.inspect()?;
        assert!(ordinary.get("binding").is_none());
        assert!(!ordinary.to_string().contains("address"));
        if matches!(mode, Mode::Personal | Mode::Volunteer) {
            assert!(case.rt.farm_request(case.inspection(true)).is_err());
            continue;
        }
        let device = case.rt.db.identity().id();
        let original = case.rt.farm_request(case.inspection(true))?;
        let check = |value: Value| -> Result<()> {
            let checked: FarmBinding = serde_json::from_value(value)?;
            let (inspection, private) = checked.checked_parts(&device, &case.inspection(true))?;
            assert_eq!(inspection, ordinary);
            let recipient: Value = serde_json::from_slice(&private)?;
            assert_eq!(recipient, original["binding"]);
            assert!(recipient["pair"]["wallet_signature"].is_string());
            assert_eq!(
                recipient["assignment"]["value"]["expires_at"],
                case.rt.state.lock().farm.grants[&case.project].expires_at
            );
            assert!(
                checked
                    .checked_parts(&device, &case.inspection(false))
                    .is_err()
            );
            assert!(
                checked
                    .checked_parts(&signer.id(), &case.inspection(true))
                    .is_err()
            );
            Ok(())
        };
        check(original.clone())?;
        for path in [
            "/inspect/agent",
            "/inspect/scope",
            "/inspect/signer",
            "/binding/pair/challenge/value/device",
            "/binding/registration/value/agent",
            "/binding/assignment/value/inspect",
            "/binding/assignment/value/registration",
        ] {
            let mut forged = original.clone();
            *forged.pointer_mut(path).unwrap() = json!(digest(&id()));
            assert!(check(forged).is_err());
        }
        let mut forged = original.clone();
        forged["inspect"]["mode"] = if mode == Mode::Reward {
            json!("funded")
        } else {
            json!("reward")
        };
        assert!(check(forged).is_err());
        let mut extra = original.clone();
        extra["binding"]["assignment"]["value"]["private"] = json!(true);
        assert!(check(extra).is_err());
        case.rt.rewards(RewardRequest::Revoke)?;
        assert!(case.rt.farm_request(case.inspection(true)).is_err());
    }
    Ok(())
}

#[test]
fn pinning_is_a_single_use_local_decision_and_cannot_replace_active_authority() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Volunteer)?;
    let choice = Choice {
        project: case.project.clone(),
        signer: scheduler.id(),
        mode: case.mode,
        hours: 2,
        watch: false,
    };
    let pin = |choice: &Choice, approval: Option<Id>| {
        case.rt.farm_request(Request::Pin {
            choice: choice.clone(),
            approval,
        })
    };
    let revoke = || {
        case.rt.farm_request(Request::Revoke {
            project: case.project.clone(),
        })
    };
    assert!(pin(&choice, None).is_err());
    revoke()?;
    assert!(case.inspect().is_err());
    assert!(
        pin(
            &Choice {
                signer: case.rt.db.identity().id(),
                ..choice.clone()
            },
            None
        )
        .is_err()
    );
    assert!(
        pin(
            &Choice {
                signer: format!("01{}", "00".repeat(31)),
                ..choice.clone()
            },
            None
        )
        .is_err()
    );
    assert!(
        pin(
            &Choice {
                mode: Mode::Reward,
                ..choice.clone()
            },
            None
        )
        .is_err()
    );
    let preview = || -> Result<Id> {
        let r = pin(&choice, None)?;
        assert_eq!(r["project_spec"], digest(&case.view.spec));
        assert!(r["recipient"].is_null());
        assert!(case.inspect().is_err());
        Ok(r["approval"].as_str().unwrap().into())
    };
    for change in [
        Choice {
            hours: 3,
            ..choice.clone()
        },
        Choice {
            mode: Mode::Personal,
            ..choice.clone()
        },
        Choice {
            signer: Identity::generate().id(),
            ..choice.clone()
        },
    ] {
        let token = preview()?;
        assert!(pin(&change, Some(token.clone())).is_err());
        assert!(pin(&choice, Some(token)).is_err());
    }
    let token = preview()?;
    assert!(
        case.rt
            .pin_farm(
                &mut case.rt.state.lock(),
                choice.clone(),
                Some(token),
                now() + 121
            )
            .is_err()
    );
    let token = preview()?;
    revoke()?;
    assert!(pin(&choice, Some(token)).is_err());
    let token = preview()?;
    let current = pin(&choice, Some(token.clone()))?;
    assert_eq!(current["grants"][0]["signer"], scheduler.id());
    assert_eq!(current["grants"][0]["mode"], "volunteer");
    assert!(pin(&choice, Some(token.clone())).is_err());
    case.submit(&case.lease(&scheduler, 60)?)?;
    assert_eq!(revoke()?["holds"][0]["mode"], "volunteer");
    assert!(pin(&choice, Some(token)).is_err());
    assert!(case.inspect().is_err());
    Ok(())
}

#[test]
fn revoked_funding_cannot_follow_a_fresh_approval_for_the_same_worker() -> Result<()> {
    let signer = Identity::generate();
    let case = Example::mode(&signer.id(), Mode::Funded)?;
    let original = case.rt.farm_request(case.inspection(true))?;
    let stale = case.lease(&signer, 60)?;
    let (current, exported) = case.replace_funded_grant(&signer.id())?;
    let renewed: Value = serde_json::from_slice(&exported)?;
    for field in ["pair", "registration"] {
        assert_eq!(original["binding"][field], renewed[field]);
    }
    assert_ne!(original["binding"]["assignment"], renewed["assignment"]);
    assert!(case.submit(&stale).is_err());
    let new = case.lease(&signer, 60)?;
    assert_eq!(current["scope"], new.value.scope);
    case.submit(&new)?;
    assert!(case.submit(&stale).is_err());
    Ok(())
}

#[test]
fn reviewed_paid_grants_cannot_follow_wallet_replacement() -> Result<()> {
    for mode in [Mode::Reward, Mode::Funded] {
        let scheduler = Identity::generate();
        let case = Example::mode(&scheduler.id(), mode)?;
        let choice = Choice {
            project: case.project.clone(),
            signer: scheduler.id(),
            mode,
            hours: 1,
            watch: false,
        };
        let pin = |approval: Option<Id>| {
            case.rt.farm_request(Request::Pin {
                choice: choice.clone(),
                approval,
            })
        };
        case.rt.farm_request(Request::Revoke {
            project: case.project.clone(),
        })?;
        let preview = pin(None)?;
        let active = case.rt.reward_status()?;
        assert_eq!(preview["recipient"]["address"], active["address"]);
        assert_eq!(preview["recipient"]["chain_id"], active["chain_id"]);
        pin(Some(preview["approval"].as_str().unwrap().into()))?;
        let pending = case.lease(&scheduler, 60)?;
        case.rt.rewards(RewardRequest::Disable)?;
        assert!(case.submit(&pending).is_err());
        assert!(case.inspect().is_err());
    }
    Ok(())
}

#[test]
fn withdrawal_invalidates_unsigned_and_unsubmitted_wallet_work() -> Result<()> {
    for mode in [Mode::Reward, Mode::Funded] {
        let scheduler = Identity::generate();
        let case = Example::mode(&scheduler.id(), mode)?;
        let lease = case.lease(&scheduler, 60)?;
        let register = || {
            case.rt.rewards(RewardRequest::Registration {
                project: case.project.clone(),
                agent: case.agent.clone(),
            })
        };
        register()?;
        assert_eq!(case.inspect()?["scope"], lease.value.scope);
        case.rt.rewards(RewardRequest::Withdraw {
            project: case.project.clone(),
            agent: case.agent.clone(),
        })?;
        assert!(case.inspect().is_err());
        register()?;
        assert_ne!(case.inspect()?["scope"], lease.value.scope);
        assert!(case.submit(&lease).is_err());
        case.submit(&case.lease(&scheduler, 60)?)?;
    }
    Ok(())
}

#[test]
fn unavailable_wallet_preserves_ordinary_work_and_never_downgrades_held_work() -> Result<()> {
    for mode in [Mode::Reward, Mode::Funded, Mode::Personal] {
        let scheduler = Identity::generate();
        let case = Example::mode(&scheduler.id(), mode)?;
        let lease = case.lease(&scheduler, 60)?;
        case.submit(&lease)?;
        let job = case.job();
        case.rt
            .state
            .lock()
            .jobs
            .insert(job.key.clone(), job.clone());
        case.rt.db.set_local(
            "private-rewards/session/v1",
            &json!({"future_session":true}),
        )?;
        let result = case.rt.record_reward_start(&job, &case.view);
        assert_eq!(result.is_ok(), mode == Mode::Personal);
        case.rt.rewards(RewardRequest::Disable)?;
        assert_eq!(job.token.is_cancelled(), mode != Mode::Personal);
        if mode != Mode::Personal {
            assert!(case.rt.record_reward_start(&job, &case.view).is_err());
            assert!(!case.rt.state.lock().farm.accepts(&case.view, &job));
        }
        case.rt.state.lock().jobs.clear();
    }
    let ordinary = Example::mode(&Identity::generate().id(), Mode::Personal)?;
    ordinary.rt.db.set_local(
        "private-rewards/session/v1",
        &json!({"future_session":true}),
    )?;
    ordinary
        .rt
        .record_reward_start(&ordinary.job(), &ordinary.view)?;
    let project = &ordinary.project;
    let before = ordinary.rt.db.record_ids(project)?;
    assert_eq!(
        ordinary.rt.dashboard(Some(project))?["rewards"],
        json!({"state":"unavailable"})
    );
    assert_eq!(
        ordinary.rt.rewards(RewardRequest::Disable)?,
        json!({"state":"disabled"})
    );
    let identity = ordinary.rt.db.identity().clone();
    drop(ordinary.rt);
    let home = ordinary._dir.path();
    let db = Store::open(home.join("profile"), identity)?;
    let next = Runtime::new(db, home.into(), None)?;
    assert_eq!(
        next.dashboard(Some(project))?["rewards"],
        json!({"state":"disabled"})
    );
    assert_eq!(next.db.record_ids(project)?, before);
    assert!(next.db.view(project)?.tasks.contains_key(&ordinary.task));
    assert_eq!(
        next.rewards(RewardRequest::Enable)?,
        json!({"state":"enabled"})
    );
    assert!(next.activity_pairing().is_err());
    Ok(())
}

#[test]
fn stale_or_future_samples_close_farming_and_retire_an_active_permit() -> Result<()> {
    let scheduler = Identity::generate();
    for stamp in [now() - 60, now() + 60] {
        let case = Example::mode(&scheduler.id(), Mode::Personal)?;
        let rt = &case.rt;
        let permit = case.lease(&scheduler, 60)?;
        case.submit(&permit)?;
        let job = case.job();
        {
            let mut state = rt.state.lock();
            rt.check_farm_job(&state, &case.view, &job)?;
            state.jobs.insert(job.key.clone(), job.clone());
            state.sampled_at = stamp;
            assert!(rt.check_farm_job(&state, &case.view, &job).is_err());
        }
        assert_eq!(rt.farm_request(Request::Health)?["enabled"], false);
        assert!(job.token.is_cancelled());
        assert!(case.inspect().is_err());
        rt.state.lock().jobs.clear();
        rt.pressure(health());
        assert_eq!(rt.farm_request(Request::Health)?["enabled"], true);
        assert!(case.submit(&permit).is_err());
        assert!(!rt.state.lock().farm.accepts(&case.view, &job));
        case.submit(&case.lease(&scheduler, 60)?)?;
    }
    Ok(())
}

#[test]
fn lowered_energy_budget_interrupts_work_and_requires_a_fresh_permit() -> Result<()> {
    use kithrail_store::{EnergyPlan, PhysicalLimits};
    let authority = Identity::generate();
    let case = Example::mode(&authority.id(), Mode::Personal)?;
    let rt = &case.rt;
    let set = |power| {
        let now = rt.physical_limits(None, None)?;
        rt.physical_limits(
            now["expected"].as_str(),
            Some(PhysicalLimits {
                power,
                peer_mib_per_minute: None,
            }),
        )
    };
    set(Some(EnergyPlan {
        watts: 480,
        daily_wh: 10,
    }))?;
    let lease = case.lease(&authority, 60)?;
    case.submit(&lease)?;
    let job = case.job();
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    rt.pressure(health());
    assert!(!job.token.is_cancelled());
    let reserved = rt.physical_limits(None, None)?;
    assert!(reserved["charged_ws"].as_u64().unwrap() > 0);
    let stopped = set(Some(EnergyPlan {
        watts: 240,
        daily_wh: 1,
    }))?;
    assert_eq!(stopped["can_compute"], false);
    assert!(job.token.is_cancelled());
    rt.state.lock().jobs.clear();
    let paused = rt.dashboard(Some(&case.project))?;
    assert_eq!(paused["blocked"], "Daily electricity allowance exhausted");
    assert_eq!(paused["automatic_guest_blocked"], paused["blocked"]);
    assert!(case.inspect().is_err());
    assert_eq!(set(None)?["can_compute"], true);
    assert!(rt.dashboard(Some(&case.project))?["blocked"].is_null());
    assert!(case.submit(&lease).is_err());
    assert!(!rt.state.lock().farm.accepts(&case.view, &job));
    case.submit(&case.lease(&authority, 120)?)?;
    let fresh = case.job();
    assert!(rt.state.lock().farm.accepts(&case.view, &fresh));
    Ok(())
}

#[test]
fn only_an_owner_approved_local_agent_can_start_and_stop_a_conditioned_objective() -> Result<()> {
    for mode in [Mode::Personal, Mode::Volunteer, Mode::Reward, Mode::Funded] {
        let scheduler = Identity::generate();
        let scenario = Example::mode(&scheduler.id(), mode)?;
        let ticket = scenario.lease(&scheduler, 60)?;
        let mut changed = ticket.value.clone();
        changed.mode = if mode == Mode::Personal {
            Mode::Reward
        } else {
            Mode::Personal
        };
        assert!(scenario.submit(&scheduler.sign(DOMAIN, changed)).is_err());
        scenario.exercise(&ticket, None, None)?;
    }
    Ok(())
}

#[test]
fn stops_before_delivery_revoked_pairings_permit_refresh_and_resumed_activity() -> Result<()> {
    let scheduler = Identity::generate();
    let example = Example::setup(&scheduler.id())?;
    let rt = &example.rt;
    assert!(
        example
            .submit(&example.lease(&Identity::generate(), 60)?)
            .is_err()
    );
    assert!(example.submit(&example.lease(&scheduler, 3601)?).is_err());
    let early = example.lease(&scheduler, 60)?;
    rt.farm_request(Request::Stop {
        id: early.value.nonce.clone(),
    })?;
    assert!(example.submit(&early).is_err());
    let ticket = example.lease(&scheduler, 60)?;
    example.submit(&ticket)?;
    let renewed = example.lease(&scheduler, 90)?;
    example.submit(&renewed)?;
    assert!(example.submit(&ticket).is_err());
    let job = example.job();
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    let mut active = health();
    active.idle_secs = Some(0);
    rt.pressure(active);
    assert!(job.token.is_cancelled());
    assert!(rt.state.lock().farm.active.is_empty());
    assert!(example.inspect().is_err());
    rt.state.lock().jobs.clear();
    rt.pressure(health());
    let verify = example.lease(&scheduler, 90)?;
    rt.rewards(RewardRequest::Revoke)?;
    assert!(example.submit(&verify).is_err());
    assert!(!rt.state.lock().farm.accepts(&example.view, &job));
    Ok(())
}

#[test]
fn release_needs_the_exact_stopped_lease_even_after_a_second_expiry() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::setup(&scheduler.id())?;
    let rt = &case.rt;
    let key = target(&case.project, "goal");
    let release = |expected: Id| {
        rt.farm_request(Request::Release {
            project: case.project.clone(),
            objective: "goal".into(),
            expected,
            acknowledge_unpaid: true,
        })
    };
    let expire = || -> Result<Id> {
        rt.state.lock().farm.active.get_mut(&key).unwrap().deadline = Instant::now();
        let status = rt.farm_request(Request::Status)?;
        assert_eq!(Queue::load(&rt.db)?.status()["holds"], status["holds"]);
        Ok(status["holds"][0]["expected"]
            .as_str()
            .context("missing release revision")?
            .into())
    };
    case.submit(&case.lease(&scheduler, 60)?)?;
    assert!(rt.farm_request(Request::Status)?["holds"][0]["expected"].is_null());
    let stale = expire()?;
    case.submit(&case.lease(&scheduler, 120)?)?;
    assert!(release(stale.clone()).is_err());
    let current = expire()?;
    assert_ne!(current, stale);
    assert!(release(stale).is_err());
    assert_eq!(Queue::load(&rt.db)?.conditions.holds.len(), 1);
    release(current.clone())?;
    assert!(release(current).is_err());
    assert!(Queue::load(&rt.db)?.conditions.holds.is_empty());
    Ok(())
}

#[test]
fn pre_revision_profiles_still_require_review_on_the_original_device() -> Result<()> {
    let hold: Hold =
        serde_json::from_value(json!({"project":"p","objective":"o","mode":"reward"}))?;
    let mut queue = Queue {
        device: Identity::generate().id(),
        ..Default::default()
    };
    let old = queue.release_revision(&hold);
    queue.device = Identity::generate().id();
    assert_ne!(queue.release_revision(&hold), old);
    assert!(
        serde_json::from_value::<Request>(json!({
            "action":"release","project":"p","objective":"o","acknowledge_unpaid":true
        }))
        .is_err()
    );
    Ok(())
}

#[test]
fn refreshed_authority_retains_one_owner_hold_and_never_reuses_an_old_permit() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::mode(&scheduler.id(), Mode::Volunteer)?;
    let rt = &case.rt;
    let first = case.lease(&scheduler, 30)?;
    case.submit(&first)?;
    let job = case.job();
    rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    let mut latest = first.value.nonce.clone();
    for n in 1..=16 {
        rt.pressure(health());
        let next = case.lease(&scheduler, 30 + n * 30)?;
        case.submit(&next)?;
        // A delayed stop for the old nonce cannot cancel a newer
        // authorization or release its volunteer restriction.
        rt.farm_request(Request::Stop { id: latest })?;
        latest = next.value.nonce;
        let state = rt.state.lock();
        assert_eq!(state.farm.active.len(), 1);
        assert_eq!(state.farm.conditions.holds.len(), 1);
        assert!(state.farm.accepts(&case.view, &job));
        assert!(state.farm.excludes_issuance(&case.view, &job));
        assert!(!job.token.is_cancelled());
    }
    assert!(case.submit(&first).is_err());
    rt.farm_request(Request::Stop { id: latest })?;
    assert!(job.token.is_cancelled());
    let hold = Queue::load(&rt.db)?;
    assert!(hold.held(&case.view, &job).is_some());
    assert!(hold.excludes_issuance(&case.view, &job));
    assert_eq!(hold.conditions.used.len(), 17);
    Ok(())
}

#[test]
fn nonce_retention_is_bounded_across_a_simulated_week_of_renewals_and_late_stops() -> Result<()> {
    // Simulated seconds, independent of the separate wall-clock soak.
    let mut queue = Queue::default();
    for minute in 0..(7 * 24 * 60) {
        let at = 1_980_000_000 + minute * 60;
        queue.prune(at)?;
        queue
            .conditions
            .used
            .insert(digest(&("lease", minute)), at + 180);
        if minute % 15 == 0 {
            queue
                .conditions
                .used
                .insert(digest(&("stop", minute)), at + 3600);
        }
        assert!(queue.conditions.used.len() <= 7);
    }
    let last = queue.conditions.clock;
    assert!(queue.prune(last - 1).is_err());
    queue.prune(last + 3600)?;
    assert!(queue.conditions.used.is_empty());
    for n in 0..MAX_RECEIPTS {
        queue
            .conditions
            .used
            .insert(digest(&("capacity", n)), last + 3700);
    }
    assert!(queue.prune(last + 3699).is_err());
    assert!(serde_json::to_vec(&queue.conditions)?.len() < 512 * 1024);
    queue.prune(last + 3700)?;
    assert!(queue.conditions.used.is_empty());
    Ok(())
}

#[test]
fn rollback_inside_a_lease_revokes_authority_and_preserves_conditioned_work() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::setup(&scheduler.id())?;
    let permit = case.lease(&scheduler, 300)?;
    case.submit(&permit)?;
    let old_refresh = case.lease(&scheduler, 450)?;
    let job = case.job();
    let mut unrelated = case.job();
    unrelated.task = Some(id());
    {
        let mut state = case.rt.state.lock();
        assert!(state.farm.accepts(&case.view, &job));
        for item in [job.clone(), unrelated.clone()] {
            state.jobs.insert(item.key.clone(), item);
        }
        let at = permit.value.issued_at;
        assert!(!state.expire_farm_grants(at + 90));
        assert!(state.expire_farm_grants(at + 60));
        assert!(job.token.is_cancelled());
        assert!(!unrelated.token.is_cancelled());
        assert!(state.farm.active.is_empty() && state.farm.grants.is_empty());
        assert!(!state.farm.accepts(&case.view, &job));
        assert!(!state.expire_farm_grants(at + 120));
        assert!(state.farm.status()["clock_hold"].is_string());
        state.jobs.clear();
    }
    let persisted = Queue::load(&case.rt.db)?;
    assert!(persisted.held(&case.view, &job).is_some());
    assert!(!persisted.accepts(&case.view, &job));
    assert_eq!(case.rt.farm_request(Request::Health)?["enabled"], false);
    let authorize = || {
        case.rt.farm_request(Request::Authorize {
            project: case.project.clone(),
            signer: scheduler.id(),
            hours: 1,
            mode: case.mode,
        })
    };
    assert!(authorize().is_err());
    // Simulate a corrected local clock without modifying system time.
    case.rt.state.lock().farm.observed = now();
    assert!(case.inspect().is_err());
    authorize()?;
    assert!(case.submit(&old_refresh).is_err());
    assert!(case.submit(&permit).is_err());
    case.submit(&case.lease(&scheduler, 240)?)?;
    Ok(())
}

#[test]
fn expired_grants_and_changed_objectives_cannot_use_a_previously_signed_request() -> Result<()> {
    let scheduler = Identity::generate();
    let case = Example::setup(&scheduler.id())?;
    let ticket = case.lease(&scheduler, 60)?;
    case.submit(&ticket)?;
    let retry = case.lease(&scheduler, 90)?;
    let job = case.job();
    let tag = target(&case.project, "goal");
    {
        let mut inner = case.rt.state.lock();
        inner.jobs.insert(job.key.clone(), job.clone());
        inner.farm.active.get_mut(&tag).unwrap().deadline = Instant::now();
    }
    case.rt.expire_farm();
    assert!(job.token.is_cancelled());
    case.rt.state.lock().jobs.clear();
    case.rt.db.append(
        &case.project,
        Action::Objective {
            id: "goal".into(),
            title: "Revise the guide".into(),
            priority: Priority::Directed,
            revision: 2,
        },
    )?;
    assert!(case.submit(&retry).is_err());
    case.rt.farm_request(Request::Revoke {
        project: case.project.clone(),
    })?;
    assert!(case.inspect().is_err());
    Ok(())
}

pub(super) fn private_file(dir: &Path, name: &str) -> Result<Vec<u8>> {
    use std::{fs, io::Read};
    let path = dir.join(name);
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(kithrail_windows::NO_FOLLOW);
    }
    let file = opts.open(path)?;
    ensure!(file.metadata()?.is_file(), "expected a regular file");
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 4096, "oversized handoff file");
    Ok(bytes)
}

#[test]
#[ignore = "requires the independent offline Kithrail Farming scheduler"]
fn signed_farm_handoff() -> Result<()> {
    let dir = PathBuf::from(
        std::env::var_os("KITHRAIL_FARM_TEST").context("provide a private test directory")?,
    );
    let meta = dir.symlink_metadata()?;
    ensure!(
        dir.is_absolute() && meta.is_dir(),
        "expected a private directory"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() },
            "private directory required"
        );
    }
    #[cfg(windows)]
    kithrail_windows::check_private(&dir, true)?;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Public {
        signer: String,
    }
    let signer: Public = serde_json::from_slice(&private_file(&dir, "dispatch-public.json")?)?;
    let mode = match std::env::var("KITHRAIL_TEST_FARM_MODE").as_deref() {
        Ok("personal") | Err(std::env::VarError::NotPresent) => Mode::Personal,
        Ok("volunteer") => Mode::Volunteer,
        Ok("reward") => Mode::Reward,
        Ok("funded") => Mode::Funded,
        _ => bail!("expected personal, volunteer, reward or funded dispatch"),
    };
    // Even in a disposable profile, paid modes require a separate pairing
    // and signed agent registration before the scheduler can preview work.
    let witness = std::env::var("KITHRAIL_TEST_OBJECTIVE_WITNESS").as_deref() == Ok("1");
    ensure!(
        !witness || mode == Mode::Reward,
        "an independent implementation witness requires reward mode"
    );
    let watched = std::env::var("KITHRAIL_TEST_DAEMON_INBOX").as_deref() == Ok("1");
    let scheduled_stop = std::env::var("KITHRAIL_TEST_FARM_STOP").as_deref() == Ok("1");
    let sessionless = std::env::var("KITHRAIL_TEST_FARM_HEADLESS").as_deref() == Ok("1");
    ensure!(
        !sessionless || (mode == Mode::Volunteer && watched && scheduled_stop),
        "sessionless test requires a supervised volunteer and external stop"
    );
    let binding_only = std::env::var("KITHRAIL_TEST_FARM_BINDING_ONLY").as_deref() == Ok("1");
    let renewal = std::env::var("KITHRAIL_TEST_FARM_RENEWAL").as_deref() == Ok("1");
    ensure!(!renewal || binding_only, "renewal requires inspection only");
    ensure!(
        !binding_only || (mode == Mode::Funded && !watched && !scheduled_stop),
        "binding-only tests require funded mode without a scheduler inbox or a stop request"
    );
    let complete = std::env::var("KITHRAIL_TEST_FARM_COMPLETION").as_deref() == Ok("1");
    ensure!(
        !complete
            || (mode == Mode::Funded && !watched && !scheduled_stop && !binding_only && !witness),
        "completion requires a separate disposable funded assignment"
    );
    let review_vote = match std::env::var("KITHRAIL_TEST_FARM_REVIEW").as_deref() {
        Err(std::env::VarError::NotPresent) => None,
        Ok("approve") if complete => Some(true),
        Ok("reject") if complete => Some(false),
        _ => bail!("a funded review requires completion and an approve or reject vote"),
    };
    let permits = match std::env::var_os("KITHRAIL_TEST_PUBLIC_PERMITS") {
        None => false,
        Some(value) if value == "1" => true,
        _ => bail!("invalid public permit exercise flag"),
    };
    let rotate = match std::env::var_os("KITHRAIL_TEST_FARM_ROTATION") {
        None => false,
        Some(value) if value == "1" => true,
        _ => bail!("invalid scheduler rotation flag"),
    };
    ensure!(
        !rotate || (watched && mode == Mode::Reward && !witness && !binding_only),
        "scheduler rotation requires a supervised reward assignment without a witness"
    );
    if let Some(public) = std::env::var_os("KITHRAIL_TEST_PUBLIC_REWARD_ROTATION") {
        ensure!(
            public == "1"
                && rotate
                && !permits
                && std::env::var_os("KITHRAIL_TEST_PUBLIC_POOL").is_none(),
            "public reward rotation requires its own supervised reward session"
        );
        return super::public::tests::reward_rotation::exercise(&dir, &signer.signer);
    }
    if let Some(public_pool) = std::env::var_os("KITHRAIL_TEST_PUBLIC_POOL") {
        ensure!(
            public_pool == "1" && binding_only && !renewal,
            "public pool handoff requires a separate funded binding fixture"
        );
        return super::public::tests::paired_pool(&dir, &signer.signer, permits);
    }
    ensure!(
        !permits,
        "public permits require the isolated public pool fixture"
    );
    let case = Example::build_for(
        &signer.signer,
        mode,
        Some(&dir),
        witness || complete,
        review_vote,
    )?;
    if sessionless {
        case.rt.pressure(headless::sessionless()?);
        assert!(case.inspect().is_err());
        let mut limits = case.rt.settings().contribution;
        limits.headless = true;
        case.rt.contribution(limits, None, None)?;
        assert_eq!(case.rt.farm_request(Request::Status)?["grants"], json!([]));
    }
    let inbox = watched
        .then(|| supervised::start_public(&case, &signer.signer))
        .transpose()?;
    if sessionless {
        headless::export(&case, inbox.as_deref(), &dir, false)?;
    }
    let save = |name: &str, v: &Value| -> Result<()> {
        kithrail_store::save_private(&dir.join(name), serde_json::to_vec(v)?.as_slice())?;
        Ok(())
    };
    let inspect = case.inspect()?;
    if matches!(mode, Mode::Reward | Mode::Funded) {
        let request = || case.export_request(true, witness, complete);
        let record: FarmBinding = serde_json::from_value(case.rt.farm_request(request())?)?;
        let export = record.checked_export(&case.rt.db.identity().id(), &request())?;
        assert_eq!(inspect, export.inspect);
        kithrail_store::save_private(&dir.join("binding.json"), export.binding.as_slice())?;
        if witness {
            let proof = export
                .objective_witness
                .context("expected objective witness")?;
            kithrail_store::save_private(&dir.join("witness.json"), proof.as_slice())?;
        }
        if witness || complete {
            save(
                "farm-brief.json",
                &case.rt.attestation(&case.project, "goal", None)?,
            )?;
        }
    }
    save("inspect.json", &inspect)?;
    if rotate {
        return rotation::exercise(
            &case,
            &dir,
            inbox.as_deref().context("missing supervised inbox")?,
            &signer.signer,
            inspect,
        );
    }
    if binding_only {
        // An accelerated private network can verify the matching funded
        // offer. It must never cause this fixture to take a live assignment.
        if renewal {
            let (updated, binding) = case.replace_funded_grant(&signer.signer)?;
            kithrail_store::save_private(&dir.join("renewal-binding.json"), binding.as_slice())?;
            save("renewal-inspect.json", &updated)?;
        }
        ensure!(
            !dir.join("lease.json").try_exists()? && inbox.is_none(),
            "inspection cannot accept permits"
        );
        let state = case.rt.state.lock();
        ensure!(
            state.farm.active.is_empty() && state.jobs.is_empty(),
            "inspection unexpectedly dispatched work"
        );
        return Ok(());
    }
    if witness {
        case.wallet
            .as_ref()
            .context("missing paired project owner")?
            .roster(&case.rt, &case.project, "goal")?;
    }
    let start = Instant::now();
    while !dir.join("lease.json").try_exists()? {
        ensure!(
            start.elapsed() < Duration::from_secs(180),
            "timed out waiting for the local test scheduler"
        );
        std::thread::sleep(Duration::from_millis(80));
    }
    case.rt.pressure(if sessionless {
        headless::sessionless()?
    } else {
        health()
    });
    let permit: Signed<Permit> = serde_json::from_slice(&private_file(&dir, "lease.json")?)?;
    if complete {
        return completion::deliver(&case, &dir, &permit);
    }
    let result = case.exercise(
        &permit,
        scheduled_stop.then_some(dir.as_path()),
        inbox.as_deref(),
    )?;
    if let Some(folder) = inbox {
        case.rt.farm_request(Request::Revoke {
            project: case.project.clone(),
        })?;
        case.rt.poll_inboxes()?;
        ensure!(
            !folder.try_exists()?,
            "the closed scheduler left an active inbox"
        );
        save(
            "inbox-receipt.json",
            &json!({
                "id":permit.value.nonce,"mode":mode,"consumed":true,"stopped":true,
                "replay_rejected":result["replay_rejected"],"retired":true,
            }),
        )?;
    }
    save("status.json", &result)?;
    Ok(())
}
