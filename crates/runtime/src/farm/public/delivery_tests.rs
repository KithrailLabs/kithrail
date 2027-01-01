//! Synthetic source and check reports with five real signing devices. No
//! guest, provider, repository publication or payment occurs in this test.
use super::*;
use kithrail_project::{ChangeSet, Edit, Proposal};

fn replicate(from: &Store, to: &Store) -> Result<()> {
    to.ingest(P, &from.records(P, &from.record_ids(P)?)?)?;
    for oid in from.object_ids(P)? {
        assert_eq!(to.put(P, &from.get(P, &oid)?)?, oid);
    }
    Ok(())
}

fn panel(f: &mut Example, agreement: Id) -> Result<Vec<Arc<Runtime>>> {
    let owner = &f.owner.db;
    let mut judges = Vec::new();
    for name in ["checks", "review-one", "review-two"] {
        let peer = node(f._dir.path(), name)?;
        let invite = owner.invite(
            P,
            kithrail_core::Grant {
                device: peer.db.identity().device(),
                role: Role::Executor,
                expires: 0,
                trusted: true,
            },
            600,
        )?;
        peer.db.join(&owner.identity().id(), &invite)?;
        judges.push(peer);
    }
    owner.append(P, Action::Pause { paused: true })?;
    let groups = || ReviewGroups::Independent {
        groups: [&f.owner, &f.worker]
            .into_iter()
            .chain(judges.iter())
            .map(|peer| vec![peer.db.identity().id()])
            .collect(),
        exclude: vec![],
    };
    let proposal = f.owner.review_groups(P, Some(groups()), None)?;
    assert_eq!(proposal["eligible_operators"], 4);
    f.owner.review_groups(
        P,
        Some(groups()),
        proposal["approval"].as_str().map(str::to_owned),
    )?;
    owner.append(P, Action::Pause { paused: false })?;
    for peer in &judges {
        peer.db.update(P, &owner.charter(P)?)?;
    }
    let l = &f.packet.listing.value;
    f.packet = f.owner.issue_public(Offer {
        device: l.device.clone(),
        project: P.into(),
        objective: O.into(),
        revision: 1,
        language: l.language.clone(),
        license: l.license.clone(),
        mode: Mode::Funded,
        scheduler: f.rules.scheduler.clone(),
        agreement: Some(agreement),
    })?;
    Ok(judges)
}

fn report(db: &Store, c: &Candidate, reviewer: Option<Id>) -> Result<Finding> {
    let view = db.view(P)?;
    let check = &view.spec.checks[0];
    let report = kithrail_isolation::Report {
        version: 1,
        spec: c.spec.clone(),
        artifact: c.artifact.clone(),
        check: check.name.clone(),
        recipe: digest(check),
        status: 0,
        stdout: "synthetic passed".into(),
        stderr: String::new(),
        truncated: false,
        millis: 1,
        screenshot: None,
        reviewer,
    };
    report.verify(&view.spec, &c.artifact)?;
    Ok(Finding {
        check: check.name.clone(),
        passed: true,
        proof: db.put(P, &serde_json::to_vec(&report)?)?,
        failure: None,
    })
}

#[tokio::test]
async fn only_the_listed_public_author_can_attest_an_external_adoption() -> Result<()> {
    exercise(None).await
}

#[tokio::test]
#[ignore = "requires the paired Kithrail Network public delivery verifier and disposable identities"]
async fn paired_funded_public_adoption() -> Result<()> {
    let dir = std::path::PathBuf::from(
        std::env::var_os("KITHRAIL_FARM_TEST").context("provide a private test directory")?,
    );
    files::directory(&dir)?;
    for name in [
        "challenge.json",
        "response.json",
        "target.json",
        "terms.json",
        "open.json",
        "start.json",
        "result.json",
    ] {
        ensure!(absent(&dir.join(name)), "expected a fresh exchange");
    }
    tokio::time::timeout(Duration::from_secs(90), exercise(Some(&Exchange(&dir))))
        .await
        .context("timed out waiting for the public delivery verifier")?
}

fn absent(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

struct Exchange<'a>(&'a Path);

impl Exchange<'_> {
    // The optional Network process controls a disposable wallet on its own
    // private chain. It supplies only a public address and a signed response.
    async fn pair(&self, worker: &Arc<Runtime>) -> Result<()> {
        let path = self.0.join("request.json");
        let Some(mode) = std::env::var_os("KITHRAIL_TEST_PUBLIC_WALLET") else {
            ensure!(absent(&path), "unexpected wallet request");
            return rewards::tests::pair_disposable(worker);
        };
        ensure!(mode == "1", "unknown public test wallet mode");
        let request: Value = serde_json::from_slice(&files::read_private(&path)?)?;
        let dir = self.0.to_owned();
        let rt = worker.clone();
        tokio::task::spawn_blocking(move || rewards::tests::WalletFixture::pair_in(&rt, dir))
            .await??;
        files::directory(self.0)?;
        files::read_private(&self.0.join("response.json"))?;
        let status = worker.reward_status()?;
        ensure!(
            status["state"] == "paired"
                && status["chain_id"] == request["chain_id"]
                && status["address"] == request["address"]
                && status["contract_wallet"] == false,
            "unexpected test wallet pairing"
        );
        Ok(())
    }

    async fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<T> {
        let path = self.0.join(name);
        while !path.try_exists()? {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        files::directory(self.0)?;
        Ok(serde_json::from_slice(&files::read_private(&path)?)?)
    }

    fn save(&self, name: &str, body: Value) -> Result<()> {
        files::directory(self.0)?;
        let raw = serde_json::to_vec(&body)?;
        ensure!(raw.len() <= 256 * 1024, "oversized test exchange");
        kithrail_store::save_private(&self.0.join(name), raw.as_slice())?;
        Ok(())
    }

    async fn terms(&self, f: &mut Example) -> Result<Id> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Dispatch {
            signer: Id,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Terms {
            agreement: Id,
            work: Id,
        }
        let dispatch: Dispatch = self.read("dispatch-public.json").await?;
        f.rules.scheduler = Some(dispatch.signer);
        let worker = &f.worker;
        // Register this same provider identity on a different local project
        // first. Only its signed registration leaves the worker's private store.
        let db = &worker.db;
        let private = db.create(ProjectSpec::observe("Local notes", "Organize local notes."))?;
        let device = db.identity().id();
        let profile = db
            .local(&workflow::profile_key(&f.agent))?
            .context("missing profile")?;
        let agent = prompts::agent(&worker.settings().bindings["local"], &device, profile)?;
        ensure!(agent.id() == f.agent && private != P);
        db.append(&private, Action::Profile { agent })?;
        let original = worker.rewards(RewardRequest::Registration {
            project: private,
            agent: f.agent.clone(),
        })?;
        f.enable()?;
        let described = f.owner.public_work(Request::Describe {
            project: P.into(),
            objective: O.into(),
            revision: 1,
        })?;
        let publisher = &f.owner.db;
        let expires_at = publisher
            .charter(P)?
            .current()
            .execution_grant(&device, now())?
            .expires;
        ensure!(!db.projects()?.iter().any(|p| p == P));
        self.save(
            "target.json",
            json!({
                "original": original, "project": P, "device": device, "agent": f.agent,
                "publisher": publisher.identity().id(), "objective": O,
                "spec": described["spec"], "work": described["work"], "expires_at": expires_at,
            }),
        )?;
        let terms: Terms = self.read("terms.json").await?;
        ensure!(described["work"] == terms.work && hash(&terms.agreement));
        Ok(terms.agreement)
    }

    async fn start(
        &self,
        f: &Example,
        owner: &Signed<ObjectiveObservation>,
    ) -> Result<(Id, Permit)> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Start {
            challenge: Id,
            permit: Signed<Permit>,
        }
        let worker = &f.worker;
        worker.restore_public_scheduler(P)?;
        let public = worker.public_work(Request::Binding { project: P.into() })?;
        let request = || crate::farm::Request::Inspect {
            project: P.into(),
            objective: O.into(),
            agent: f.agent.clone(),
            kind: Kind::Implement,
            mode: Mode::Funded,
            binding: true,
            objective_witness: false,
            guided_delivery: false,
        };
        let record: crate::FarmBinding = serde_json::from_value(worker.farm_request(request())?)?;
        let checked = record.checked_export(&worker.db.identity().id(), &request())?;
        let binding: Value = serde_json::from_slice(&checked.binding)?;
        ensure!(
            public["listing"] == json!(&f.packet.listing)
                && checked.inspect["signer"] == json!(&f.rules.scheduler)
                && !f.accepts(&f.job()?)?
                && Queue::load(&worker.db)?
                    .conditions
                    .holds
                    .contains_key(&target(P, O))
                && worker.state.lock().jobs.is_empty(),
            "the funded task must wait for an authorized permit"
        );
        self.save(
            "open.json",
            json!({
                "owner":owner, "listing":public["listing"], "base_scope":public["base_scope"],
                "inspect":checked.inspect, "binding":binding,
            }),
        )?;
        let Start { challenge, permit } = self.read("start.json").await?;
        ensure!(hash(&challenge) && permit.value.scope == checked.inspect["scope"]);
        worker.pressure(health());
        let accepted = worker.farm_request(crate::farm::Request::Submit {
            permit: Box::new(permit.clone()),
        })?;
        ensure!(accepted["id"] == permit.value.nonce && f.accepts(&f.job()?)?);
        ensure!(
            worker
                .farm_request(crate::farm::Request::Submit {
                    permit: Box::new(permit.clone()),
                })
                .is_err()
        );
        Ok((challenge, permit.value))
    }
}

async fn receipt(peer: &Arc<Runtime>, candidate: &str) -> Result<String> {
    let raw = peer
        .control(crate::control::Control::Contribution {
            project: P.into(),
            candidate: candidate.into(),
        })
        .await?;
    let signed: Signed<kithrail_core::ContributionStatement> = serde_json::from_value(raw)?;
    signed.verify(kithrail_core::CONTRIBUTION_DOMAIN, &peer.db.identity().id())?;
    Ok(serde_json::to_string(&signed)?)
}

async fn exercise(exchange: Option<&Exchange<'_>>) -> Result<()> {
    let mut f = Example::new(Mode::Funded, false)?;
    f.rules.max_tasks_per_project = 2;
    let old = f.packet.listing.clone();
    let agreement = match exchange {
        Some(exchange) => {
            exchange.pair(&f.worker).await?;
            exchange.terms(&mut f).await?
        }
        None => {
            rewards::tests::pair_disposable(&f.worker)?;
            f.enable()?;
            old.value
                .agreement
                .clone()
                .context("missing test agreement")?
        }
    };
    let judges = panel(&mut f, agreement)?;
    let owner = &f.owner.db;
    let author = &f.worker.db;
    let listing = &f.packet.listing;
    let task = &listing.value.task;
    ensure!(listing.value.work == old.value.work && listing.value.spec == old.value.spec);
    let observe = |peer: &Runtime, request: Option<Id>, signed: &Signed<Listing>| {
        peer.attestation_for_listing(P, O, request, Some(signed))
    };
    assert!(observe(&f.owner, None, &old).is_err());
    let mut wrong = listing.clone();
    wrong.value.agreement = Some(digest("a different paid job"));
    assert!(observe(&f.owner, None, &wrong).is_err());
    let initial: Signed<ObjectiveObservation> =
        serde_json::from_value(observe(&f.owner, None, listing)?)?;
    initial.verify(ATTESTATION_DOMAIN, &owner.identity().id())?;
    assert_eq!(initial.value.brief.operators.len(), 5);
    let ordinary = f.owner.attestation(P, O, None)?;
    assert_eq!(
        ordinary["value"]["brief"]["operators"]
            .as_object()
            .unwrap()
            .len(),
        4
    );
    assert_ne!(
        ordinary["value"]["brief"]["policy"],
        initial.value.brief.policy
    );
    assert!(
        owner
            .charter(P)?
            .current()
            .evaluator(&author.identity().id(), now())
            .is_none()
    );

    f.submit(json!(&f.packet))?;
    f.replicate()?;
    f.worker.pressure(health());
    f.worker.enroll_public(P).await?;
    assert!(observe(&f.worker, None, listing).is_err());
    let (challenge, permit) = match exchange {
        Some(exchange) => {
            let (challenge, permit) = exchange.start(&f, &initial).await?;
            (challenge, Some(permit))
        }
        None => (digest("one funded public implementation"), None),
    };
    let view = author.view(P)?;
    let change = ChangeSet::create(
        &f.worker.tree(&view).await?,
        task,
        Proposal {
            summary: "Require open doors and a free seat for boarding".into(),
            edits: vec![Edit {
                path: "boarding.py".into(),
                repo: "demo".into(),
                content: "def can_board(a,b,stopped,doors,seats):\n    return a == b and stopped and doors and seats > 0\n".into(),
                remove: false,
            }],
        },
    )?;
    let job = f.job()?;
    if permit.is_some() {
        ensure!(f.accepts(&job)? && f.worker.state.lock().farm.excludes_issuance(&view, &job));
        f.worker.record_reward_start(&job, &view)?;
    }
    let Operation::Implement { attempt, score } = &job.op else {
        anyhow::bail!("expected the listed implementation")
    };
    author.append(
        P,
        Action::Claim {
            task: task.clone(),
            agent: f.agent.clone(),
            attempt: attempt.clone(),
            until: permit
                .as_ref()
                .map_or_else(|| now() + 120, |p| p.expires_at),
            score: *score,
            basis: Some(view.tasks[task].basis(&view.spec)),
        },
    )?;
    author.append(
        P,
        Action::Start {
            attempt: attempt.clone(),
        },
    )?;
    if permit.is_some() {
        ensure!(f.accepts(&job)?, "the public work permit lapsed");
    }
    author.append(
        P,
        Action::Submit {
            attempt: attempt.clone(),
            changes: change.repositories(),
            artifact: author.put(P, &serde_json::to_vec(&change)?)?,
            coauthors: Default::default(),
            usage: Default::default(),
            rebased_from: None,
        },
    )?;
    if let Some(permit) = permit {
        f.worker
            .farm_request(crate::farm::Request::Stop { id: permit.nonce })?;
        ensure!(!f.accepts(&job)?);
    }
    replicate(author, owner)?;
    let state = owner.view(P)?;
    let candidate = state
        .candidates
        .values()
        .next()
        .context("missing signed proposal")?;
    for (i, peer) in judges.iter().enumerate() {
        let db = &peer.db;
        replicate(owner, db)?;
        let action = if i == 0 {
            Action::Validate {
                candidate: candidate.id.clone(),
                checks: vec![report(db, candidate, None)?],
            }
        } else {
            let mut agent = view.agents[&f.agent].clone();
            agent.node = db.identity().id();
            agent.capabilities.insert("review".into());
            let reviewer = agent.id();
            db.append(P, Action::Profile { agent })?;
            Action::Review {
                candidate: candidate.id.clone(),
                reviewer: reviewer.clone(),
                approve: true,
                blocking: false,
                evidence: "Confirmed the boarding conditions in the fixture.".into(),
                suggestion: None,
                reruns: vec![report(db, candidate, Some(reviewer))?],
            }
        };
        db.append(P, action)?;
        replicate(db, owner)?;
    }
    assert!(observe(&f.owner, Some(challenge.clone()), listing).is_err());
    owner.append(
        P,
        Action::Adopt {
            candidate: candidate.id.clone(),
            commits: vec![ExternalCommit {
                repo: "demo".into(),
                base: view.spec.repos[0].revision.clone(),
                commit: "a".repeat(40),
                tree: "b".repeat(40),
            }],
        },
    )?;
    let mut result = None;
    let mut observations = Vec::new();
    for peer in [&f.owner, &f.worker].into_iter().chain(judges.iter()) {
        if peer.db.identity().id() != owner.identity().id() {
            replicate(owner, &peer.db)?;
        }
        let signed: Signed<ObjectiveObservation> =
            serde_json::from_value(observe(peer, Some(challenge.clone()), listing)?)?;
        signed.verify(ATTESTATION_DOMAIN, &peer.db.identity().id())?;
        assert_eq!(signed.value.brief, initial.value.brief);
        let completed = signed
            .value
            .result
            .as_ref()
            .context("missing adopted work")?;
        assert_eq!(completed.tasks[0].authors, [author.identity().id()]);
        assert_eq!(
            completed.tasks[0].status,
            kithrail_core::Delivery::Integrated
        );
        assert_eq!(completed, result.get_or_insert_with(|| completed.clone()));
        observations.push(signed);
    }
    assert!(f.worker.attestation(P, O, Some(challenge)).is_err());
    assert!(
        author
            .charter(P)?
            .current()
            .evaluator(&author.identity().id(), now())
            .is_none()
    );
    // The next listing follows the adopted revision, with a new source
    // snapshot. A different permission set must not hitch a ride on it.
    let adopted = owner.view(P)?;
    let assignment = f.worker.settings().projects[P].clone();
    assert!(assignment.covers(&adopted));
    let mut unrelated = adopted.clone();
    unrelated.spec.repos[0]
        .writable
        .push("check_boarding.py".into());
    assert!(!assignment.covers(&unrelated));
    let mut snapshot = view.snapshot.clone().unwrap();
    let mut manifest: kithrail_project::Archive =
        serde_json::from_slice(&owner.get(P, &snapshot.manifest)?)?;
    let changed = &change.changes[0];
    let content = changed.bytes()?.unwrap();
    let file = manifest.index.get_mut(&changed.destination()).unwrap();
    snapshot.bytes = snapshot.bytes - file.file.size + content.len() as u64;
    file.chunk = owner.put(P, &content)?;
    file.offset = 0;
    file.file.size = content.len() as u64;
    file.file.oid = kithrail_project::blob_hash(&content);
    snapshot.spec = digest(&adopted.spec);
    manifest.spec = snapshot.spec.clone();
    snapshot.chunks = manifest.chunks();
    snapshot.manifest = owner.put(P, &serde_json::to_vec(&manifest)?)?;
    owner.append(P, Action::Snapshot { snapshot })?;
    let offer = next_task(&f, "capacity", Some(digest(&id())))?;
    let second = f.owner.public_work(Request::Issue { offer })?;
    replicate(owner, author)?;
    f.submit(second)?;
    f.worker.pressure(health());
    f.worker.enroll_public(P).await?;
    assert_eq!(f.worker.settings().projects[P].spec, adopted.spec);
    assert!(
        Queue::load(author)?
            .conditions
            .holds
            .contains_key(&target(P, O))
    );
    if let Some(exchange) = exchange {
        ensure!(observations.len() == 5);
        exchange.save(
            "result.json",
            json!({
                "observations": observations,
                "author": receipt(&f.worker, &candidate.id).await?,
                "validator": receipt(&judges[0], &candidate.id).await?,
            }),
        )?;
    }
    Ok(())
}
