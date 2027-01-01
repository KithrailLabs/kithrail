//! Controlled signed-document fixture. All identities, report payloads and
//! wallets are disposable. These are four logical operators on one computer.
use super::*;
use kithrail_project::ChangeSet;

fn publish(peer: &Store, owner: &Store, project: &str, action: Action) -> Result<()> {
    peer.update(project, &owner.charter(project)?)?;
    peer.ingest(
        project,
        &owner.records(project, &owner.record_ids(project)?)?,
    )?;
    peer.append(project, action)?;
    owner.ingest(project, &peer.records(project, &peer.record_ids(project)?)?)?;
    Ok(())
}
fn profile(db: &Store) -> Agent {
    Agent {
        generation: None,
        weight_license: None,
        node: db.identity().id(),
        provider: "local".into(),
        model: "fixture-language-worker".into(),
        family: "fixture".into(),
        profile: Profile {
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
            personality: None,
        },
        capabilities: ["implement".to_owned(), "review".to_owned()].into(),
        context: 8192,
    }
}

#[test]
fn registered_before_work_and_only_after_independent_delivery() -> Result<()> {
    let (key, address) = wallet();
    let home = tempfile::tempdir()?;
    let rt = runtime(&home, &Identity::generate())?;
    rt.rewards(RewardRequest::Enable)?;
    let response = approve(&key, request(&rt, &address)?)?;
    accept(&rt, &response)?;
    let (registration, receipt, observation) = deliver(&rt, true, None)?;
    assert_eq!(registration["value"]["address"], address);
    assert_eq!(receipt["value"]["address"], address);
    assert_eq!(
        registration["value"]["activation"],
        response.challenge.hash()
    );
    assert_eq!(registration["value"]["agent"], receipt["value"]["agent"]);
    assert_eq!(registration["value"]["node"], receipt["value"]["node"]);
    assert_eq!(receipt["value"]["worker"], "agent");
    assert_eq!(receipt["value"]["kind"], "authored");
    assert_eq!(
        observation["value"]["result"]["tasks"][0]["proposal"],
        receipt["value"]["candidate"]
    );
    assert_eq!(receipt["value"]["device"], rt.db.identity().id());
    assert!(!receipt.to_string().contains("Fixture Worker"));
    assert!(!receipt.to_string().contains("fixture-language-worker"));
    assert!(!receipt.to_string().contains("private station"));
    Ok(())
}

#[test]
fn no_retroactive_receipt_for_a_volunteer() -> Result<()> {
    let (key, address) = wallet();
    let home = tempfile::tempdir()?;
    let rt = runtime(&home, &Identity::generate())?;
    rt.rewards(RewardRequest::Enable)?;
    accept(&rt, &approve(&key, request(&rt, &address)?)?)?;
    let (_, receipt, _) = deliver(&rt, false, None)?;
    assert!(receipt.is_null());
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FarmRequest {
    challenge: Id,
}

struct Farm<'a> {
    wallet: Option<&'a WalletFixture>,
    request: &'a dyn Fn() -> Result<FarmRequest>,
    send: &'a dyn Fn(&str, &Value) -> Result<()>,
}

#[test]
fn accepted_document_has_four_independent_observations_of_the_same_challenge() -> Result<()> {
    let (key, address) = wallet();
    let home = tempfile::tempdir()?;
    let rt = runtime(&home, &Identity::generate())?;
    rt.rewards(RewardRequest::Enable)?;
    accept(&rt, &approve(&key, request(&rt, &address)?)?)?;
    let challenge = digest(&id());
    let reports = Mutex::new(std::collections::BTreeMap::new());
    let exchange = Farm {
        wallet: None,
        request: &|| {
            Ok(FarmRequest {
                challenge: challenge.clone(),
            })
        },
        send: &|name, data| {
            ensure!(
                reports
                    .lock()
                    .insert(name.to_owned(), data.clone())
                    .is_none(),
                "duplicate output"
            );
            Ok(())
        },
    };
    let (registration, receipt, _) = deliver(&rt, true, Some(exchange))?;
    let reports = reports.lock();
    assert_eq!(reports.len(), 6);
    assert_eq!(reports["farm-registration.json"], registration);
    let mut seen = std::collections::BTreeSet::new();
    for file in [
        "farm-owner.json",
        "farm-peer-0.json",
        "farm-peer-1.json",
        "farm-peer-2.json",
    ] {
        let signed: Signed<ObjectiveObservation> = serde_json::from_value(reports[file].clone())?;
        signed.verify(ATTESTATION_DOMAIN, &signed.value.observer)?;
        assert!(seen.insert(signed.value.observer));
        assert_eq!(
            reports[file]["value"]["brief"],
            reports["farm-brief.json"]["value"]["brief"]
        );
        let result = &reports[file]["value"]["result"];
        assert_eq!(result, &reports["farm-owner.json"]["value"]["result"]);
        assert_eq!(result["challenge"], challenge);
        assert_eq!(
            result["tasks"][0]["proposal"],
            receipt["value"]["candidate"]
        );
        assert_eq!(result["tasks"][0]["status"], "accepted_document");
        assert_eq!(
            result["tasks"][0]["authors"],
            json!([rt.db.identity().id()])
        );
    }
    Ok(())
}

pub(crate) fn enroll_reviewers(
    rt: &Runtime,
    root: &std::path::Path,
    project: &str,
    peer_count: usize,
) -> Result<Vec<Store>> {
    let owner = &rt.db;
    let peers = (0..peer_count)
        .map(|i| Store::open(root.join(i.to_string()), Identity::generate()))
        .collect::<Result<Vec<_>>>()?;
    for peer in &peers {
        let invite = owner.invite(
            project,
            Grant {
                device: peer.identity().device(),
                role: Role::Executor,
                expires: 0,
                trusted: true,
            },
            600,
        )?;
        peer.join(&owner.identity().id(), &invite)?;
    }
    owner.append(project, Action::Pause { paused: true })?;
    let groups = || ReviewGroups::Independent {
        groups: std::iter::once(owner)
            .chain(peers.iter())
            .map(|s| vec![s.identity().id()])
            .collect(),
        exclude: vec![],
    };
    let preview = rt.review_groups(project, Some(groups()), None)?;
    rt.review_groups(
        project,
        Some(groups()),
        preview["approval"].as_str().map(str::to_owned),
    )?;
    owner.append(project, Action::Pause { paused: false })?;
    for peer in &peers {
        peer.update(project, &owner.charter(project)?)?;
        peer.ingest(
            project,
            &owner.records(project, &owner.record_ids(project)?)?,
        )?;
    }
    Ok(peers)
}

fn deliver(rt: &Runtime, enrolled: bool, farm: Option<Farm<'_>>) -> Result<(Value, Value, Value)> {
    let home = tempfile::tempdir()?;
    let owner = &rt.db;
    let spec = ProjectSpec::observe("Document", "Describe stable ranking for a private station.");
    let p = owner.create(spec.clone())?;
    let peers = enroll_reviewers(rt, home.path(), &p, 3)?;
    let agent = profile(owner).id();
    owner.append(
        &p,
        Action::Profile {
            agent: profile(owner),
        },
    )?;
    for db in &peers[1..] {
        publish(db, owner, &p, Action::Profile { agent: profile(db) })?;
    }
    let register = |agent: &str| {
        rt.rewards(RewardRequest::Registration {
            project: p.clone(),
            agent: agent.into(),
        })
    };
    assert!(register(&profile(&peers[1]).id()).is_err());
    let hardware = register("device")?;
    assert_eq!(hardware["value"]["worker"], "device");
    let registration = register(&agent)?;
    assert_eq!(registration["value"]["worker"], "agent");
    assert_ne!(hardware["value"]["agent"], registration["value"]["agent"]);
    assert_eq!(registration, register(&agent)?);
    owner.append(
        &p,
        Action::Objective {
            id: "goal".into(),
            title: "Describe stable sorting".into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    owner.append(
        &p,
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
    let request = if let Some(exchange) = &farm {
        (exchange.send)("farm-registration.json", &registration)?;
        (exchange.send)("farm-brief.json", &rt.attestation(&p, "goal", None)?)?;
        if let Some(wallet) = exchange.wallet {
            wallet.roster(rt, &p, "goal")?;
        } else {
            check_roster(rt, &p, "goal", None)?;
        }
        let request = (exchange.request)()?;
        ensure!(
            valid_hash(&request.challenge) && request.challenge != "0".repeat(64),
            "invalid farm challenge"
        );
        Some(request)
    } else {
        None
    };
    let v = owner.view(&p)?;
    let job = Job {
        key: id(),
        project: p.clone(),
        agent: Some(agent.clone()),
        task: Some(task.clone()),
        spec: digest(&spec),
        epoch: v.epoch,
        start: now(),
        op: Operation::Implement {
            attempt: "first".into(),
            score: 80,
        },
        token: CancellationToken::new(),
        provider: None,
    };
    rt.admission(&job, &v, !enrolled)?;
    owner.append(
        &p,
        Action::Claim {
            basis: None,
            task: task.clone(),
            agent: agent.clone(),
            attempt: "first".into(),
            score: 80,
            until: now() + 180,
        },
    )?;
    owner.append(
        &p,
        Action::Start {
            attempt: "first".into(),
        },
    )?;
    let edit=ChangeSet{version:1,task:task.clone(),spec:digest(&spec),bases:spec.revisions(),
        summary:"For tied results, keep query order. Stable sorting preserves the original positions of items with equal scores, so moving a station within a tie changes the result.".into(),
        changes:vec![]};
    let artifact = owner.put(&p, &serde_json::to_vec(&edit)?)?;
    owner.append(
        &p,
        Action::Submit {
            attempt: "first".into(),
            artifact: artifact.clone(),
            changes: Default::default(),
            coauthors: Default::default(),
            usage: Usage::default(),
            rebased_from: None,
        },
    )?;
    let c = owner.view(&p)?.attempts["first"].result.clone().unwrap();
    let export = || {
        rt.rewards(RewardRequest::Receipt {
            project: p.clone(),
            candidate: c.clone(),
            agent: agent.clone(),
            kind: Some(ContributionKind::Authored),
            contribution: None,
        })
    };
    assert!(export().is_err());
    let scope = json!({"check":"scope","task":task,"spec":digest(&spec),"artifact":artifact,"accepted":true});
    let proof = owner.put(&p, &serde_json::to_vec(&scope)?)?;
    publish(
        &peers[0],
        owner,
        &p,
        Action::Validate {
            candidate: c.clone(),
            checks: vec![Finding {
                failure: None,
                check: "scope".into(),
                passed: true,
                proof: proof.clone(),
            }],
        },
    )?;
    for review in &peers[1..] {
        assert!(export().is_err());
        publish(
            review,
            owner,
            &p,
            Action::Review {
                candidate: c.clone(),
                reviewer: profile(review).id(),
                approve: true,
                blocking: false,
                evidence: "Verified that a tied query still gives the same output order.".into(),
                reruns: vec![],
                suggestion: None,
            },
        )?;
    }
    assert_eq!(
        owner.view(&p)?.candidates[&c].gate(v.epoch, &spec),
        Gate::Approved
    );
    if !enrolled {
        register(&agent)?;
        rt.admission(&job, &owner.view(&p)?, false)?;
        assert!(
            export()
                .unwrap_err()
                .to_string()
                .contains("no active registration")
        );
        return Ok((registration, Value::Null, Value::Null));
    }
    let first_peer = peers[0].identity().id();
    if let (Some(exchange), Some(request)) = (farm, request) {
        owner.append(
            &p,
            Action::Accept {
                candidate: c.clone(),
                receipts: vec![],
            },
        )?;
        let attest =
            |daemon: &Runtime| daemon.attestation(&p, "goal", Some(request.challenge.clone()));
        (exchange.send)("farm-owner.json", &attest(rt)?)?;
        for (i, peer) in peers.into_iter().enumerate() {
            peer.update(&p, &owner.charter(&p)?)?;
            peer.ingest(&p, &owner.records(&p, &owner.record_ids(&p)?)?)?;
            for oid in [&artifact, &proof] {
                assert_eq!(peer.put(&p, &owner.get(&p, oid)?)?, *oid);
            }
            let daemon = Runtime::new(peer, home.path().join(format!("observer-{i}")), None)?;
            (exchange.send)(&format!("farm-peer-{i}.json"), &attest(&daemon)?)?;
        }
    }
    let receipt = export()?;
    let reg: Signed<Registration> = serde_json::from_value(registration.clone())?;
    reg.verify(REGISTRATION, &owner.identity().id())?;
    let part = receipt["value"]["contribution"]
        .as_str()
        .context("missing contribution")?;
    let binding = digest(&("reward-authorization/v1", &reg.value, part));
    let observation = rt.attestation(&p, "goal", Some(binding))?;
    let options = rt.rewards(RewardRequest::Parts {
        project: p.clone(),
        candidate: c.clone(),
    })?;
    assert_eq!(options["parts"].as_array().unwrap().len(), 1);
    assert_eq!(options["parts"][0]["agent"], agent);
    let handoff = |acknowledge_private| {
        rt.rewards(RewardRequest::Handoff {
            project: p.clone(),
            candidate: c.clone(),
            agent: agent.clone(),
            kind: Some(ContributionKind::Authored),
            contribution: Some(part.to_owned()),
            acknowledge_private,
        })
    };
    assert!(handoff(false).is_err());
    let bundle = handoff(true)?;
    assert_eq!(
        bundle,
        json!({"registration":registration,"receipt":receipt,"observation":observation})
    );
    let checked: WorkHandoff = serde_json::from_value(bundle.clone())?;
    checked.verify(&owner.identity().id())?;
    assert!(checked.verify(&first_peer).is_err());
    // Even a correctly re-signed role change cannot turn an author into
    // an independent reviewer, nor swap out the referenced artifact.
    for (field, replacement) in [
        ("kind", json!("approved")),
        ("candidate", json!("7".repeat(64))),
    ] {
        let mut swapped = bundle.clone();
        swapped["receipt"]["value"][field] = replacement;
        swapped["receipt"] = serde_json::to_value(owner.identity().sign(
            "kithrail/private-reward-receipt/v1",
            serde_json::from_value::<super::super::proof::Proof>(
                swapped["receipt"]["value"].clone(),
            )?,
        ))?;
        assert!(
            serde_json::from_value::<WorkHandoff>(swapped)?
                .verify(&owner.identity().id())
                .is_err()
        );
    }
    let mut malformed = bundle.clone();
    malformed["observation"]["value"]["brief"]["private_prompt"] = json!("do not forward");
    assert!(serde_json::from_value::<WorkHandoff>(malformed).is_err());
    let mut forged = bundle.clone();
    forged["receipt"]["value"]["issued_at"] = json!(1);
    assert!(
        serde_json::from_value::<WorkHandoff>(forged)?
            .verify(&owner.identity().id())
            .is_err()
    );
    assert_eq!(export()?, receipt);
    rt.rewards(RewardRequest::Revoke)?;
    assert_eq!(export()?, receipt);
    assert_eq!(handoff(true)?, bundle);
    owner.revoke(&p, &first_peer)?;
    assert!(export().is_err());
    assert!(handoff(true).is_err());
    Ok((registration, receipt, observation))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WalletInfo {
    chain_id: u64,
    address: String,
}

pub(crate) struct WalletFixture(PathBuf);

fn check_roster(
    rt: &Runtime,
    project: &str,
    objective: &str,
    request: Option<FarmRoster>,
) -> Result<Value> {
    let request = if let Some(request) = request {
        request
    } else {
        let signed: Signed<ObjectiveObservation> =
            serde_json::from_value(rt.attestation(project, objective, None)?)?;
        let brief = signed.value.brief;
        let members = brief
            .operators
            .values()
            .map(|g| {
                (
                    g.clone(),
                    FarmSeat {
                        operator: Identity::generate().id(),
                        agent: None,
                    },
                )
            })
            .collect();
        FarmRoster {
            version: 1,
            domain: digest(&"domain"),
            brief,
            members,
            issued_at: now(),
            expires_at: now() + 600,
        }
    };
    let preview = rt.authorize_roster(project, objective, request.clone(), None)?;
    assert_eq!(preview["request"], serde_json::to_value(&request)?);
    let approval = preview["approval"]
        .as_str()
        .context("missing private preview")?;
    let mut mismatch = request.clone();
    mismatch.domain = digest(&id());
    assert!(
        rt.authorize_roster(project, objective, mismatch, Some(approval))
            .is_err()
    );
    let mut mismatch = request.clone();
    mismatch.brief.policy = digest(&id());
    assert!(
        rt.authorize_roster(project, objective, mismatch, None)
            .is_err()
    );
    let signed = rt.authorize_roster(project, objective, request.clone(), Some(approval))?;
    let parsed: Signed<FarmRoster> = serde_json::from_value(signed.clone())?;
    parsed.verify(ROSTER_DOMAIN, &rt.db.identity().id())?;
    assert_eq!(parsed.value, request);
    assert!(
        rt.authorize_roster(project, objective, request, Some(approval))
            .is_err()
    );
    Ok(signed)
}

impl WalletFixture {
    pub(crate) fn pair(rt: &Runtime) -> Result<Self> {
        let dir = PathBuf::from(
            std::env::var_os("KITHRAIL_PAIR_DIR").context("set a private pairing directory")?,
        );
        Self::pair_in(rt, dir)
    }
    pub(crate) fn pair_in(rt: &Runtime, dir: PathBuf) -> Result<Self> {
        let md = dir.symlink_metadata()?;
        ensure!(
            dir.is_absolute() && md.is_dir(),
            "expected a private directory"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                md.mode() & 0o077 == 0 && md.uid() == unsafe { libc::geteuid() },
                "private directory required"
            );
        }
        #[cfg(windows)]
        kithrail_windows::check_private(&dir, true)?;
        let wallet = Self(dir);
        let input: WalletInfo = serde_json::from_slice(&wallet.read("request.json")?)
            .context("private test address required")?;
        rt.rewards(RewardRequest::Enable)?;
        let challenge = rt.rewards(RewardRequest::Challenge {
            chain_id: input.chain_id,
            address: input.address,
        })?;
        wallet.write("challenge.json", &challenge)?;
        let response: PairingResponse = serde_json::from_slice(&wallet.read("response.json")?)
            .map_err(|_| anyhow::anyhow!("invalid test pairing file"))?;
        accept(rt, &response)?;
        assert!(accept(rt, &response).is_err());
        Ok(wallet)
    }
    pub(crate) fn read(&self, name: &str) -> Result<Vec<u8>> {
        self.read_up_to(name, 4096)
    }

    fn read_up_to(&self, name: &str, limit: usize) -> Result<Vec<u8>> {
        use std::{fs, io::Read, thread, time::Instant};
        let start = Instant::now();
        let path = self.0.join(name);
        while !path.try_exists()? {
            ensure!(
                start.elapsed() < Duration::from_secs(240),
                "timed out waiting for a test wallet"
            );
            thread::sleep(Duration::from_millis(70));
        }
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
        ensure!(file.metadata()?.is_file(), "expected a regular test file");
        let mut data = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut data)?;
        ensure!(data.len() <= limit, "oversized test file");
        Ok(data)
    }
    pub(crate) fn roster(&self, rt: &Runtime, project: &str, objective: &str) -> Result<()> {
        if std::env::var("KITHRAIL_TEST_ROSTER").as_deref() != Ok("1") {
            return Ok(());
        }
        self.commission(rt, project, objective)
    }
    pub(crate) fn commission(&self, rt: &Runtime, project: &str, objective: &str) -> Result<()> {
        let request: FarmRoster =
            serde_json::from_slice(&self.read_up_to("roster-request.json", CONTRIBUTION_LIMIT)?)?;
        let signed = check_roster(rt, project, objective, Some(request))?;
        self.write("roster-owner.json", &signed)
    }
    pub(crate) fn write(&self, name: &str, data: &Value) -> Result<()> {
        kithrail_store::save_private(&self.0.join(name), serde_json::to_vec(data)?.as_slice())?;
        Ok(())
    }
    pub(crate) fn challenge(&self) -> Result<Id> {
        Ok(serde_json::from_slice::<FarmRequest>(&self.read("farm-request.json")?)?.challenge)
    }
}

#[test]
#[ignore = "requires the separate disposable private wallet interoperability test"]
fn paired_wallet_work() -> Result<()> {
    let home = tempfile::tempdir()?;
    let rt = runtime(&home, &Identity::generate())?;
    let wallet = WalletFixture::pair(&rt)?;
    let request = || -> Result<FarmRequest> {
        Ok(FarmRequest {
            challenge: wallet.challenge()?,
        })
    };
    let write = |name: &str, data: &Value| wallet.write(name, data);
    let farm = (std::env::var("KITHRAIL_TEST_FARM").as_deref() == Ok("1")).then_some(Farm {
        wallet: Some(&wallet),
        request: &request,
        send: &write,
    });
    let (registration, receipt, observation) = deliver(&rt, true, farm)?;
    write("registration.json", &registration)?;
    write("receipt.json", &receipt)?;
    write(
        "handoff.json",
        &json!({"registration":registration,"receipt":receipt,"observation":observation}),
    )?;
    write("observation.json", &observation)?;
    Ok(())
}
