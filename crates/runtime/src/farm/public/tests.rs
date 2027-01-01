use super::*;
use crate::farm::tests::health;
use kithrail_identity::Identity;
use kithrail_isolation::Config;
use kithrail_providers::{Binding, Stream};
use std::path::Path;

const P: &str = "valley";
const O: &str = "boarding";

#[path = "delivery_tests.rs"]
mod delivery_tests;
pub(in crate::farm) mod reward_rotation;

// Independent fixture shared with the offline Kithrail Network verifier.
// This is a synthetic signature, with no wallet or device authentication.
#[test]
fn public_listing_wire_and_permit_are_stable() -> Result<()> {
    let raw = r#"{"value":{"version":1,"publisher":"e28a8970753332bd72fef413e6b0b2ef1b4aadda7aa2c141f233712a6876b351","device":"d4eec1869fb1b8a4e817516ad5a931557cb56805c3eb16e8f3a803d647df7869","project":"orchard","policy":"1111111111111111111111111111111111111111111111111111111111111111","spec":"2222222222222222222222222222222222222222222222222222222222222222","snapshot":"3333333333333333333333333333333333333333333333333333333333333333","objective":"sort","revision":3,"task":"sort/3/stable","work":"4444444444444444444444444444444444444444444444444444444444444444","language":"rust","license":"Apache-2.0","mode":"funded","scheduler":"772c8a442b7db06e166cfbc1ccbcbcde6f3eba76a4e98ef3ffc519502237d6ef","agreement":"5555555555555555555555555555555555555555555555555555555555555555","issued_at":1800000000,"expires_at":1800003600},"signature":"c9V2jUt3KWdDdvV3xENsl-c_guWkmjNQ6Q6nC7fqcs1BCy_TQG5vzC0m5XrU0jH9fB0VZ06LLEhpZDt7dhUvAQ"}"#;
    let mut listing: Signed<Listing> = serde_json::from_str(raw)?;
    let l = &listing.value;
    assert_eq!(serde_json::to_string(&listing)?, raw);
    l.check(l.issued_at)?;
    listing.verify(LISTING, &l.publisher)?;
    assert_eq!(
        listing.hash(),
        "0f7942f9419102238c6465fad91a6d2cc07f0a00d2b0d18f05332399c9215ae6"
    );
    assert_eq!(
        permit_scope(&"66".repeat(32), &listing, l.agreement.as_ref().unwrap()),
        "904ce6ab8e8a349b558be83cdcc1d17686edce0b308a702038e1aea20e07eca3"
    );
    assert!(l.check(l.issued_at - 1).is_err() && l.check(l.expires_at).is_err());
    listing.value.agreement = None;
    assert!(listing.value.check(listing.value.issued_at).is_err());
    listing.value.mode = Mode::Volunteer;
    // A scheduler can pace unpaid work only on a newly signed listing.
    listing.value.check(listing.value.issued_at)?;
    assert!(listing.verify(LISTING, &listing.value.publisher).is_err());
    // Same synthetic publisher and fields as above, independently signed
    // with PyNaCl for an unpaid listing. Farming verifies the same bytes.
    listing.signature =
        "LsHI6HwdG1e6NHm17THZqDSIeWoXAtytt4H4vGWrmDBBIzDfTAdYR5e9HqjHQIH1Ttkw2G_GRo48DXiPMzFUCA"
            .into();
    listing.verify(LISTING, &listing.value.publisher)?;
    assert_eq!(
        listing.hash(),
        "60e209bd012402c1f80127d5fb6f0618c157308f409899a869a8c782d6065ba8"
    );
    assert_eq!(
        volunteer_scope(&"66".repeat(32), &listing),
        "c9737d08bbe9a61b448d2a97655d8822bd238016f36f5dc073deed0fea8b43e1"
    );
    listing.value.agreement = Some("55".repeat(32));
    assert!(listing.value.check(listing.value.issued_at).is_err());
    listing.value.agreement = None;
    listing.value.scheduler = None;
    listing.value.check(listing.value.issued_at)?;
    assert!(listing.verify(LISTING, &listing.value.publisher).is_err());
    listing.value.license = "NoAssertion".into();
    assert!(listing.value.check(listing.value.issued_at).is_err());
    let mut missing = json!(&listing);
    missing["value"]
        .as_object_mut()
        .unwrap()
        .remove("scheduler");
    assert!(serde_json::from_value::<Signed<Listing>>(missing).is_err());
    Ok(())
}

struct Example {
    owner: Arc<Runtime>,
    worker: Arc<Runtime>,
    agent: Id,
    packet: Delivery,
    rules: Rules,
    scheduler: Identity,
    _dir: tempfile::TempDir,
}

fn node(root: &Path, name: &str) -> Result<Arc<Runtime>> {
    let home = root.join(name);
    std::fs::create_dir_all(home.join("guests"))?;
    Runtime::new(
        Store::open(home.join("data"), Identity::generate())?,
        home,
        None,
    )
}

impl Example {
    fn new(mode: Mode, real_guest: bool) -> Result<Self> {
        Self::build(mode, real_guest, None)
    }

    fn build(mode: Mode, real_guest: bool, pool: Option<(&Path, &str, bool)>) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let owner = node(dir.path(), "owner")?;
        let worker = node(dir.path(), "worker")?;
        let scheduler = Identity::generate();
        let paid = mode != Mode::Volunteer;
        let (mut spec, mut snapshot, mut objects) = kithrail_project::example()?;
        if !real_guest {
            // Admission tests exercise signed source replication with no
            // installed toolchains. They never start a guest or provider.
            spec.toolchains.clear();
            spec.protected_paths.clear();
            snapshot.spec = digest(&spec);
            let mut archive: kithrail_project::Archive = serde_json::from_slice(&objects[1])?;
            archive.spec = snapshot.spec.clone();
            objects[1] = serde_json::to_vec(&archive)?;
            snapshot.manifest = blake3::hash(&objects[1]).to_hex().to_string();
        }
        owner.db.initialize(
            P,
            spec,
            None,
            &objects,
            vec![
                Action::Snapshot { snapshot },
                Action::Objective {
                    id: O.into(),
                    title: "Require open doors to board in boarding.py".into(),
                    priority: Priority::Directed,
                    revision: 1,
                },
                Action::Plan {
                    objective: O.into(),
                    revision: 1,
                    tasks: vec![Work {
                        key: "conditions".into(),
                        domain: "code".into(),
                        title: "Fix the conditions in boarding.py".into(),
                        criteria: vec!["Only allow boarding with open doors and free seats".into()],
                        depends: vec![],
                        risk: Risk::Routine,
                        needs: Default::default(),
                    }],
                },
            ],
        )?;
        let grant_until = now() + 1800;
        owner.db.invite(
            P,
            kithrail_core::Grant {
                device: worker.db.identity().device(),
                role: Role::Executor,
                trusted: false,
                expires: grant_until,
            },
            900,
        )?;
        let rules = Rules {
            publishers: BTreeSet::from([owner.db.identity().id()]),
            languages: BTreeSet::from(["python".into()]),
            licenses: BTreeSet::from(["Apache-2.0".into()]),
            binding: "local".into(),
            mode,
            scheduler: paid
                .then(|| pool.map_or_else(|| scheduler.id(), |(_, signer, _)| signer.to_owned())),
            max_projects: 1,
            max_tasks_per_project: 1,
            max_snapshot_mib: 1,
            hours: 1,
            watch_permits: pool.is_some_and(|(_, _, watch)| watch),
            sources: Vec::new(),
        };
        let described = owner.public_work(Request::Describe {
            project: P.into(),
            objective: O.into(),
            revision: 1,
        })?;
        let scratch = worker.home.join("guests");
        if !real_guest {
            // This fixture supplies its own offline VM descriptor without
            // invoking the image installer that normally creates scratch.
            std::fs::create_dir_all(&scratch)?;
        }
        let mut binding = crate::tests::local("none", &["implement", "review", "plan"]);
        binding.projects.clear();
        worker.configure(Settings {
            bindings: Map::from([(binding.id.clone(), binding)]),
            contribution: Contribution {
                enabled: true,
                ..Default::default()
            },
            vm: if real_guest {
                Some(crate::tests::environment(&scratch)?)
            } else {
                None
            },
            ..Default::default()
        })?;
        if !real_guest {
            worker.state.lock().settings.vm = Some(Config {
                helper: worker.home.join("unavailable"),
                image: worker.home.join("unavailable"),
                scratch,
                diagnostics: false,
                limits: kithrail_isolation::Limits {
                    // This admission-only fixture never writes a VM disk.
                    min_free_mib: 256,
                    ..Default::default()
                },
            });
        }
        let agent = workflow::identity(
            &worker.db.identity().id(),
            &worker.settings().bindings["local"],
        );
        let profile = prompts::connection_profile(&prompts::sample_profile("Fixture").to_string())?;
        worker
            .db
            .set_local(&workflow::profile_key(&agent), &profile)?;
        worker.pressure(health());
        let agreement = if let Some((dir, _, _)) = pool {
            Some(open_agreement(
                dir,
                &worker,
                &rules,
                &described,
                grant_until,
            )?)
        } else {
            paid.then(|| digest(&id()))
        };
        let packet: Delivery = serde_json::from_value(owner.public_work(Request::Issue {
            offer: Box::new(Offer {
                project: P.into(),
                objective: O.into(),
                revision: 1,
                device: worker.db.identity().id(),
                language: "python".into(),
                license: "Apache-2.0".into(),
                mode,
                scheduler: rules.scheduler.clone(),
                agreement,
            }),
        })?)?;
        assert_eq!(described["work"], packet.listing.value.work);
        assert_eq!(described["task"], packet.listing.value.task);
        assert!(described.get("invite").is_none());
        Ok(Self {
            owner,
            worker,
            agent,
            packet,
            rules,
            scheduler,
            _dir: dir,
        })
    }
    fn authorize(&self, approval: Option<Id>) -> Result<Value> {
        self.worker.public_work(Request::Authorize {
            rules: Box::new(self.rules.clone()),
            approval,
        })
    }

    fn enable(&self) -> Result<Value> {
        let preview = self.authorize(None)?;
        assert_eq!(preview["spending"], false);
        assert_eq!(preview["publication"], false);
        assert_eq!(preview["agent"], self.agent);
        self.authorize(Some(preview["approval"].as_str().unwrap().into()))
    }

    fn submit(&self, packet: Value) -> Result<Value> {
        self.worker.public_work(Request::Receive {
            delivery: serde_json::from_value(packet)?,
        })
    }

    async fn restart_publisher(&mut self) -> Result<()> {
        if let Some(peer) = &self.owner.peer {
            peer.close().await?;
        }
        let home = self.owner.home.clone();
        let db = Store::open(home.join("data"), self.owner.db.identity().clone())?;
        let peer = Peer::loopback(db.clone(), 0).await?;
        self.owner = Runtime::new(db, home, Some(peer))?;
        Ok(())
    }

    fn source(&self, device: Id) -> Result<kithrail_sync::offers::Pin> {
        Ok(serde_json::from_value(
            self.owner
                .public_work(Request::Source { device, hours: 1 })?,
        )?)
    }

    fn queue(&self) -> Result<Value> {
        let l = &self.packet.listing.value;
        self.owner.public_work(Request::Queue {
            offer: Box::new(Offer {
                project: l.project.clone(),
                objective: l.objective.clone(),
                revision: l.revision,
                device: l.device.clone(),
                language: l.language.clone(),
                license: l.license.clone(),
                mode: l.mode,
                scheduler: l.scheduler.clone(),
                agreement: l.agreement.clone(),
            }),
        })
    }

    async fn restart_with_peer(&mut self) -> Result<()> {
        if let Some(peer) = &self.worker.peer {
            peer.close().await?;
        } else {
            // Persist the admission-only VM descriptor from this fixture.
            self.worker
                .db
                .set_local("settings", &self.worker.settings())?;
        }
        let home = self.worker.home.clone();
        let db = Store::open(home.join("data"), self.worker.db.identity().clone())?;
        let peer = Peer::loopback(db.clone(), 0).await?;
        self.worker = Runtime::new(db, home, Some(peer))?;
        self.worker.pressure(health());
        Ok(())
    }

    async fn watched(mode: Mode) -> Result<Self> {
        let mut f = Self::new(mode, false)?;
        rewards::tests::pair_disposable(&f.worker)?;
        let manual = f.authorize(None)?;
        assert!(manual["rules"].get("watch_permits").is_none());
        assert_eq!(manual["permit_pickup"]["enabled"], false);
        f.rules.watch_permits = true;
        assert!(
            f.authorize(Some(manual["approval"].as_str().unwrap().into()))
                .is_err()
        );
        let watched = f.authorize(None)?;
        assert_eq!(watched["permit_pickup"]["local_health_report"], true);
        assert_eq!(watched["permit_pickup"]["financial_signatures"], false);
        let status = f.enable()?;
        assert_eq!(status["policy"]["value"]["rules"]["watch_permits"], true);
        f.submit(json!(&f.packet))?;
        f.replicate()?;
        f.worker.pressure(health());
        f.worker.enroll_public(P).await?;
        f.worker.restore_public_scheduler(P)?;
        Ok(f)
    }

    fn permit_dir(&self) -> Result<std::path::PathBuf> {
        let status = self.worker.farm_request(crate::farm::Request::Status)?;
        let folder = status["grants"][0]["inbox"]["folder"]
            .as_str()
            .context("missing supervised grant")?;
        let dir = self.worker.home.join(folder);
        files::directory(&dir)?;
        Ok(dir)
    }

    fn lease(&self) -> Result<Signed<Permit>> {
        let mut raw = self.worker.farm_request(crate::farm::Request::Inspect {
            project: P.into(),
            objective: O.into(),
            agent: self.agent.clone(),
            kind: Kind::Implement,
            mode: self.rules.mode,
            binding: false,
            objective_witness: false,
            guided_delivery: false,
        })?;
        raw["issued_at"] = json!(now());
        raw["expires_at"] = json!(now() + 300);
        raw["nonce"] = json!(digest(&id()));
        Ok(self
            .scheduler
            .sign(DOMAIN, serde_json::from_value::<Permit>(raw)?))
    }

    fn replicate(&self) -> Result<()> {
        let source = &self.owner.db;
        let dest = &self.worker.db;
        dest.ingest(P, &source.records(P, &source.record_ids(P)?)?)?;
        for key in source.object_ids(P)? {
            assert_eq!(dest.put(P, &source.get(P, &key)?)?, key);
        }
        Ok(())
    }

    fn job(&self) -> Result<Job> {
        let v = self.worker.db.view(P)?;
        Ok(Job {
            key: id(),
            project: P.into(),
            agent: Some(self.agent.clone()),
            task: Some(self.packet.listing.value.task.clone()),
            spec: digest(&v.spec),
            epoch: v.epoch,
            start: now(),
            op: Operation::Implement {
                attempt: id(),
                score: 100,
            },
            token: CancellationToken::new(),
            provider: Some(self.worker.state.lock().adapters["local"].clone()),
        })
    }

    fn accepts(&self, job: &Job) -> Result<bool> {
        let v = self.worker.db.view(P)?;
        let s = self.worker.state.lock();
        Ok(s.farm.accepts(&v, job) && self.worker.check_farm_job(&s, &v, job).is_ok())
    }
}

// The coordinator gets only the approved target and public commitments.
// The wallet, invitation, source, profile and policy stay in this process.
fn open_agreement(
    dir: &Path,
    worker: &Runtime,
    rules: &Rules,
    described: &Value,
    expires_at: u64,
) -> Result<Id> {
    rewards::tests::pair_disposable(worker)?;
    let authorize = |approval| {
        worker.public_work(Request::Authorize {
            rules: Box::new(rules.clone()),
            approval,
        })
    };
    let preview = authorize(None)?;
    let approved = authorize(Some(
        preview["approval"]
            .as_str()
            .context("no approval")?
            .to_owned(),
    ))?;
    let before_access = worker.db.projects()?.is_empty();
    ensure!(
        before_access
            && approved["enabled"] == true
            && preview["spending"] == false
            && preview["publication"] == false
            && preview["rules"]["mode"] == "funded"
            && !dir.join("agreement.json").try_exists()?,
        "expected a fresh, funded target before enrollment"
    );
    let input = json!({
        "open_target":{
            "device":preview["device"], "agent":preview["agent"],
            "scheduler":preview["rules"]["scheduler"], "project":P, "objective":O,
        },
        "publisher":rules.publishers.first().context("missing publisher")?,
        "work":described["work"], "spec":described["spec"], "expires_at":expires_at,
        "before_access":before_access,
    });
    kithrail_store::save_private(
        &dir.join("open-target.json"),
        serde_json::to_vec(&input)?.as_slice(),
    )?;
    let started = Instant::now();
    while !dir.join("agreement.json").try_exists()? {
        ensure!(
            started.elapsed() < Duration::from_secs(90),
            "missing signed job ID"
        );
        std::thread::sleep(Duration::from_millis(40));
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Terms {
        work: Id,
        agreement: Id,
    }
    let terms: Terms =
        serde_json::from_slice(&crate::farm::tests::private_file(dir, "agreement.json")?)?;
    ensure!(described["work"] == terms.work && hash(&terms.agreement));
    Ok(terms.agreement)
}

pub(in crate::farm) fn paired_pool(dir: &Path, scheduler: &str, permits: bool) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut example = Example::build(Mode::Funded, false, Some((dir, scheduler, permits)))?;
            let worker = &example.worker;
            example.submit(json!(&example.packet))?;
            example.replicate()?;
            worker.pressure(health());
            worker.enroll_public(P).await?;
            worker.restore_public_scheduler(P)?;
            let binding = worker.public_work(Request::Binding { project: P.into() })?;
            let request = || crate::farm::Request::Inspect {
                project: P.into(),
                objective: O.into(),
                agent: example.agent.clone(),
                kind: Kind::Implement,
                mode: Mode::Funded,
                binding: true,
                objective_witness: false,
                guided_delivery: false,
            };
            let record: crate::FarmBinding =
                serde_json::from_value(worker.farm_request(request())?)?;
            let checked = record.checked_export(&worker.db.identity().id(), &request())?;
            let held = Queue::load(&worker.db)?
                .conditions
                .holds
                .contains_key(&target(P, O));
            ensure!(
                held && !example.accepts(&example.job()?)?
                    && worker.state.lock().jobs.is_empty()
                    && !dir.join("lease.json").try_exists()?
                    && checked.inspect["signer"] == scheduler
                    && !checked.binding.is_empty(),
                "public enrollment must keep the payment hold and issue no work"
            );
            let reply = json!({"binding":binding, "inspection":checked.inspect, "held":held});
            kithrail_store::save_private(
                &dir.join("open-inspection.json"),
                serde_json::to_vec(&reply)?.as_slice(),
            )?;
            if permits {
                paired_permit(&mut example, dir, scheduler)?;
            } else {
                ensure!(worker.state.lock().farm.grants[P].inbox.is_none());
            }
            Ok(())
        })
}

// Only the explicitly selected paired trial runs this exchange. Expose
// the synthetic grant and health, never the private worker's home or keys.
fn paired_permit(example: &mut Example, dir: &Path, scheduler: &str) -> Result<()> {
    let rt = &example.worker;
    rt.pressure(health());
    rt.poll_inboxes()?;
    let grant = rt.farm_request(crate::farm::Request::Status)?["grants"][0].clone();
    ensure!(grant["project"] == P && grant["mode"] == "funded" && grant["signer"] == scheduler);
    let folder = grant["inbox"]["folder"]
        .as_str()
        .context("missing public permit inbox")?;
    ensure!(folder.strip_prefix("farm-inbox-").is_some_and(hash));
    let local = rt.home.join(folder);
    let stage = dir.join(folder);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&stage)?;
    }
    #[cfg(windows)]
    kithrail_windows::create_dir(&stage)?;
    let publish = || -> Result<()> {
        files::directory(&stage)?;
        let sample: Value =
            serde_json::from_slice(&files::read_private(&local.join("health.json"))?)?;
        ensure!(
            sample["enabled"] == true
                && sample["on_ac"] == true
                && sample["free_mib"].as_u64().is_some_and(|n| n >= 4096)
                && sample["idle_secs"].as_u64().is_some_and(|n| n >= 600)
        );
        files::broadcast(&stage, sample)
    };
    publish()?;
    kithrail_store::save_private(
        &dir.join("open-inbox.json"),
        serde_json::to_vec(&grant)?.as_slice(),
    )?;
    let started = Instant::now();
    let mut refresh = started;
    let (nonce, bytes) = loop {
        ensure!(
            started.elapsed() < Duration::from_secs(180),
            "missing public permit"
        );
        if refresh.elapsed() >= Duration::from_secs(1) {
            rt.pressure(health());
            rt.poll_inboxes()?;
            publish()?;
            refresh = Instant::now();
        }
        files::directory(&stage)?;
        let mut message = None;
        for (index, entry) in std::fs::read_dir(&stage)?.enumerate() {
            ensure!(index < 16, "unexpected public handoff files");
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            ensure!(!name.ends_with(".stop"), "public handoff was stopped");
            let Some(nonce) = name.strip_suffix(".lease.json") else {
                continue;
            };
            ensure!(hash(nonce) && message.is_none() && entry.file_type()?.is_file());
            let bytes = files::read_private(&entry.path())?;
            let signed: Signed<Permit> = serde_json::from_slice(&bytes)?;
            ensure!(
                signed.value.nonce == nonce
                    && signed.value.project == P
                    && signed.value.signer == scheduler
                    && signed.value.objective == O
            );
            message = Some((nonce.to_owned(), bytes));
        }
        if let Some(message) = message {
            break message;
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    let path = local.join(format!("{nonce}.lease.json"));
    for rejected in [0, 1] {
        rt.pressure(health());
        kithrail_store::save_private(&path, bytes.as_slice())?;
        rt.poll_inboxes()?;
        let status = rt.farm_request(crate::farm::Request::Status)?;
        ensure!(
            status["grants"][0]["inbox"]["accepted"] == 1
                && status["grants"][0]["inbox"]["rejected"] == rejected
                && status["active"].as_array().is_some_and(|a| a.len() == 1)
                && status["active"][0]["id"] == nonce
                && example.accepts(&example.job()?)?
                && !path.try_exists()?
                && rt.state.lock().jobs.is_empty()
        );
    }
    let ledger = Queue::load(&rt.db)?;
    let key = target(P, O);
    let held = ledger.conditions.holds.contains_key(&key);
    let lease = rt
        .state
        .lock()
        .farm
        .lease(&key, now())
        .cloned()
        .context("missing active permit")?;
    ensure!(
        held && ledger.conditions.used.get(&nonce) == Some(&lease.expires_at)
            && lease.nonce == nonce
            && path.with_extension("rejected").is_file()
    );
    let receipt = json!({"nonce":lease.nonce,"accepted":true,"held":held,"executed":false,"replay_rejected":true});
    kithrail_store::save_private(
        &dir.join("open-accepted.json"),
        serde_json::to_vec(&receipt)?.as_slice(),
    )?;
    if let Some(mode) = std::env::var_os("KITHRAIL_PUBLIC_PERMIT_LIFECYCLE") {
        let scenario = mode.to_str().context("invalid permit scenario")?;
        if scenario == "overlap" {
            return paired_overlap(
                example,
                dir,
                &stage,
                &local,
                serde_json::from_slice(&bytes)?,
            );
        }
        ensure!(matches!(scenario, "pause" | "expiry"));
        let end = dir.join("open-end.json");
        let deadline = Instant::now() + Duration::from_secs(90);
        while !end.try_exists()? {
            ensure!(Instant::now() < deadline, "missing public permit outcome");
            if refresh.elapsed() >= Duration::from_secs(1) {
                rt.pressure(health());
                rt.poll_inboxes()?;
                publish()?;
                refresh = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct End {
            scenario: String,
            nonce: String,
        }
        let event: End = serde_json::from_slice(&files::read_private(&end)?)?;
        ensure!(event.nonce == nonce && event.scenario == scenario);
        verify_permit_end(example, dir, &stage, &local, &lease, scenario)?;
    }
    Ok(())
}

// Accept a second signed permit through the supervised inbox while the first
// is live. No job executes. The original paid hold must survive interruption.
fn paired_overlap(
    example: &mut Example,
    dir: &Path,
    stage: &Path,
    local: &Path,
    first: Signed<Permit>,
) -> Result<()> {
    let rt = &example.worker;
    let a = &first.value;
    let key = target(P, O);
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut refresh = Instant::now();
    let second = loop {
        ensure!(
            Instant::now() < deadline && now() < a.expires_at,
            "missed live renewal"
        );
        if refresh.elapsed() >= Duration::from_secs(1) {
            rt.pressure(health());
            rt.poll_inboxes()?;
            let sample: Value =
                serde_json::from_slice(&files::read_private(&local.join("health.json"))?)?;
            ensure!(sample["enabled"] == true && sample["on_ac"] == true);
            files::broadcast(stage, sample)?;
            refresh = Instant::now();
        }
        files::directory(stage)?;
        let mut renewal = None;
        for (index, entry) in std::fs::read_dir(stage)?.enumerate() {
            ensure!(index < 16, "unexpected renewal files");
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().context("invalid overlap file")?;
            ensure!(!name.ends_with(".stop"), "unexpected early stop");
            let Some(nonce) = name.strip_suffix(".lease.json") else {
                continue;
            };
            if nonce == a.nonce {
                continue;
            }
            ensure!(hash(nonce) && renewal.is_none() && entry.file_type()?.is_file());
            let signed: Signed<Permit> =
                serde_json::from_slice(&files::read_private(&entry.path())?)?;
            ensure!(signed.value.nonce == nonce);
            renewal = Some(signed);
        }
        if let Some(signed) = renewal {
            break signed;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let b = &second.value;
    ensure!(
        a.mode == Mode::Funded
            && b.mode == Mode::Funded
            && b.signer == a.signer
            && b.project == a.project
            && b.objective == a.objective
            && b.agent == a.agent
            && b.device == a.device
            && b.kind == a.kind
            && b.scope == a.scope
            && b.nonce != a.nonce
            && a.issued_at < b.issued_at
            && (1..=3).contains(&a.expires_at.saturating_sub(b.issued_at))
            && b.expires_at == a.expires_at + 6
            && rt
                .state
                .lock()
                .farm
                .lease(&key, now())
                .is_some_and(|p| p.nonce == a.nonce)
    );
    let message = stage_lease(local, &second)?;
    rt.pressure(health());
    rt.poll_inboxes()?;
    let status = rt.farm_request(crate::farm::Request::Status)?;
    let watch = &status["grants"][0]["inbox"];
    ensure!(
        now() < a.expires_at
            && !message.try_exists()?
            && watch["accepted"] == 2
            && watch["rejected"] == 1
            && status["active"].as_array().is_some_and(|v| v.len() == 1)
            && status["active"][0]["id"] == b.nonce
            && status["active"][0]["expires_at"] == b.expires_at
            && example.accepts(&example.job()?)?
            && rt.state.lock().jobs.is_empty()
    );
    let preserved = |worker: &Runtime| -> Result<()> {
        let durable = Queue::load(&worker.db)?;
        ensure!(
            durable.conditions.holds.len() == 1
                && durable
                    .conditions
                    .holds
                    .get(&key)
                    .is_some_and(|hold| hold.mode == Mode::Funded
                        && hold.revision.as_ref() == Some(&digest(&("farm-accepted-lease/v1", b))))
                && durable.conditions.used.get(&a.nonce) == Some(&a.expires_at)
                && durable.conditions.used.get(&b.nonce) == Some(&b.expires_at)
        );
        Ok(())
    };
    preserved(rt)?;
    kithrail_store::save_private(
        &dir.join("open-renewed.json"),
        serde_json::to_vec(&json!({"nonce":a.nonce,"second_nonce":b.nonce,"held":true,
            "active":true,"accepted_leases":watch["accepted"],"executed":false}))?
        .as_slice(),
    )?;
    let end = dir.join("open-end.json");
    while !end.try_exists()? {
        ensure!(
            Instant::now() < deadline && now() < a.expires_at,
            "missed overlap stop"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let event: Value = serde_json::from_slice(&files::read_private(&end)?)?;
    ensure!(event == json!({"scenario":"overlap","nonce":a.nonce,"second_nonce":b.nonce}));
    files::directory(stage)?;
    files::directory(local)?;
    for permit in [a, b] {
        let name = format!("{}.stop", permit.nonce);
        ensure!(files::read_private(&stage.join(&name))?.is_empty());
        kithrail_store::save_private(&local.join(name), &[][..])?;
    }
    ensure!(now() < a.expires_at && example.accepts(&example.job()?)?);
    rt.poll_inboxes()?;
    let stopped = rt.farm_request(crate::farm::Request::Status)?;
    ensure!(
        stopped["grants"][0]["inbox"]["stopped"] == 2
            && stopped["active"] == json!([])
            && !example.accepts(&example.job()?)?
            && rt.state.lock().jobs.is_empty()
    );
    preserved(rt)?;

    // Reopen the actual private store with the original identity. Keep the
    // offline VM descriptor and use a fresh grant folder after the restart.
    rt.db.set_local("settings", &rt.settings())?;
    let home = rt.home.clone();
    let db = Store::open(home.join("data"), rt.db.identity().clone())?;
    example.worker = Runtime::new(db, home, None)?;
    let rt = &example.worker;
    rt.pressure(health());
    rt.restore_public_scheduler(P)?;
    let new = example.permit_dir()?;
    ensure!(new != local);
    for signed in [&first, &second] {
        let staged = stage_lease(&new, signed)?;
        rt.poll_inboxes()?;
        ensure!(!staged.try_exists()? && staged.with_extension("rejected").is_file());
    }
    preserved(rt)?;
    let restarted = rt.farm_request(crate::farm::Request::Status)?;
    let inbox = &restarted["grants"][0]["inbox"];
    ensure!(
        restarted["active"] == json!([])
            && restarted["grants"][0]["mode"] == "funded"
            && inbox["accepted"] == 0
            && inbox["rejected"] == 2
            && !example.accepts(&example.job()?)?
            && rt.state.lock().jobs.is_empty()
    );
    kithrail_store::save_private(
        &dir.join("open-ended.json"),
        serde_json::to_vec(&json!({"nonce":a.nonce,"second_nonce":b.nonce,
            "stops":stopped["grants"][0]["inbox"]["stopped"],
            "rejected_after_restart":inbox["rejected"],"held":true,"active":false,
            "executed":false,"fallback":false}))?
        .as_slice(),
    )?;
    Ok(())
}

// The Network process can signal a pause or wait out the deadline. It cannot
// decide whether the Core scheduler actually withdrew the issued permit.
fn verify_permit_end(
    example: &Example,
    dir: &Path,
    stage: &Path,
    local: &Path,
    lease: &Permit,
    scenario: &str,
) -> Result<()> {
    let rt = &example.worker;
    let nonce = &lease.nonce;
    let paused = scenario == "pause";
    let stop = format!("{nonce}.stop");
    files::directory(stage)?;
    let mut saw_stop = false;
    for (index, entry) in std::fs::read_dir(stage)?.enumerate() {
        ensure!(index < 16, "unexpected public outcome files");
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().context("non-UTF-8 public outcome")?;
        if name.ends_with(".stop") {
            ensure!(paused && name == stop && !saw_stop);
            ensure!(files::read_private(&entry.path())?.is_empty());
            saw_stop = true;
        } else if name.ends_with(".lease.json") {
            ensure!(
                name == format!("{nonce}.lease.json"),
                "unexpected new permit"
            );
        }
    }
    ensure!(saw_stop == paused);
    rt.pressure(health());
    if paused {
        ensure!(now() < lease.expires_at && example.accepts(&example.job()?)?);
        files::directory(local)?;
        kithrail_store::save_private(&local.join(&stop), &[][..])?;
    } else {
        ensure!(now() >= lease.expires_at, "permit is still live");
    }
    rt.poll_inboxes()?;
    rt.expire_farm();
    let status = rt.farm_request(crate::farm::Request::Status)?;
    let inbox = &status["grants"][0]["inbox"];
    let key = target(P, O);
    let durable = Queue::load(&rt.db)?;
    ensure!(
        status["active"] == json!([])
            && status["grants"][0]["mode"] == "funded"
            && inbox["accepted"] == 1
            && inbox["rejected"] == 1
            && inbox["stopped"] == u64::from(paused)
            && !local.join(&stop).try_exists()?
            && durable
                .conditions
                .holds
                .get(&key)
                .is_some_and(|h| h.mode == Mode::Funded)
            && !example.accepts(&example.job()?)?
    );
    {
        let state = rt.state.lock();
        ensure!(state.jobs.is_empty() && !state.farm.active.contains_key(&key));
    }
    let receipt = json!({"scenario":scenario,"nonce":nonce,"held":true,"active":false,
        "stopped":paused,"executed":false,"fallback":false});
    kithrail_store::save_private(
        &dir.join("open-ended.json"),
        serde_json::to_vec(&receipt)?.as_slice(),
    )?;
    Ok(())
}

#[tokio::test]
async fn standing_consent_pins_one_volunteer_task_and_survives_restart() -> Result<()> {
    let mut f = Example::new(Mode::Volunteer, false)?;
    assert!(f.submit(json!(&f.packet)).is_err());
    f.rules.watch_permits = true;
    assert!(f.authorize(None).is_err());
    f.rules.watch_permits = false;
    f.rules.licenses.insert("UNKNOWN".into());
    assert!(f.authorize(None).is_err());
    f.rules.licenses.remove("UNKNOWN");
    let token = f.authorize(None)?["approval"].as_str().unwrap().into();
    f.rules.max_projects = 2;
    assert!(f.authorize(Some(token)).is_err());
    f.enable()?;
    for (field, value) in [
        ("language", "rust"),
        ("license", "MIT"),
        ("project", "other"),
        ("mode", "reward"),
    ] {
        let mut delivery = json!(&f.packet);
        delivery["listing"]["value"][field] = json!(value);
        assert!(f.submit(delivery).is_err());
    }
    let mut changed = f.packet.listing.value.clone();
    changed.license = "MIT".into();
    let mut wrong = json!(&f.packet);
    wrong["listing"] = json!(f.owner.db.identity().sign(LISTING, changed));
    assert!(f.submit(wrong).is_err());
    let mut wrong = json!(&f.packet);
    wrong["invite"] = json!("missing");
    assert!(f.submit(wrong).is_err());
    assert!(f.worker.db.projects()?.is_empty());
    assert_eq!(
        f.submit(json!(&f.packet))?["awaiting_verified_snapshot"],
        true
    );
    assert_eq!(f.submit(json!(&f.packet))?["duplicate"], true);
    assert!(f.worker.enroll_public(P).await.is_err());
    assert!(!f.worker.settings().projects.contains_key(P));
    f.replicate()?;
    f.worker.pressure(Health {
        on_ac: Some(false),
        ..health()
    });
    assert!(f.worker.enroll_public(P).await.is_err());
    assert!(!f.worker.settings().projects.contains_key(P));
    f.worker.pressure(health());
    f.worker.enroll_public(P).await?;
    assert_eq!(f.worker.reward_status()?["state"], "unanswered");
    let s = f.worker.settings();
    let a = &s.projects[P];
    assert!(
        a.replicated_input
            && a.roots.is_empty()
            && !a.validation
            && !a.discover
            && a.publication.is_none()
    );
    assert_eq!(a.grants["local"], BTreeSet::from(["implement".to_owned()]));
    let job = f.job()?;
    assert!(f.accepts(&job)?);
    let v = f.worker.db.view(P)?;
    assert!(f.worker.state.lock().farm.excludes_issuance(&v, &job));
    let mut other = f.job()?;
    other.task = Some("other/1/not_here".into());
    assert!(!f.accepts(&other)?);
    other.task = job.task.clone();
    other.op = Operation::Baseline;
    assert!(!f.accepts(&other)?);
    {
        let mut s = f.worker.state.lock();
        s.settings.max_tokens -= 1;
        assert!(f.worker.check_farm_job(&s, &v, &job).is_err());
        s.settings.max_tokens += 1;
        s.jobs.insert(job.key.clone(), job.clone());
    }
    f.worker.public_work(Request::Pause)?;
    assert!(job.token.is_cancelled() && !f.accepts(&job)?);
    assert!(Public::load(&f.worker.db)?.policy(now()).is_none());
    f.worker.state.lock().jobs.clear();
    f.worker.public_work(Request::Resume)?;
    let job = f.job()?;
    assert!(Public::load(&f.worker.db)?.allows(&v, &job));
    f.owner.db.append(
        P,
        Action::Objective {
            id: O.into(),
            title: "Change the instructions".into(),
            priority: Priority::Directed,
            revision: 2,
        },
    )?;
    f.replicate()?;
    assert!(!f.accepts(&job)?);
    f.worker.public_work(Request::Revoke {
        project: Some(P.into()),
    })?;
    assert!(f.submit(json!(&f.packet)).is_err());
    assert!(!Public::load(&f.worker.db)?.allows(&v, &job));
    f.worker.public_work(Request::Revoke { project: None })?;
    assert!(Public::load(&f.worker.db)?.policy(now()).is_none());
    Ok(())
}

fn next_task(f: &Example, objective: &str, agreement: Option<Id>) -> Result<Box<Offer>> {
    f.owner.db.append(
        P,
        Action::Objective {
            id: objective.into(),
            title: format!("Update {objective} in boarding.py"),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    f.owner.db.append(
        P,
        Action::Plan {
            objective: objective.into(),
            revision: 1,
            tasks: vec![Work {
                key: "capacity".into(),
                domain: "code".into(),
                title: format!("Check {objective} in boarding.py"),
                criteria: vec!["Reject a negative passenger count".into()],
                depends: vec![],
                risk: Risk::Routine,
                needs: Default::default(),
            }],
        },
    )?;
    Ok(Box::new(Offer {
        project: P.into(),
        objective: objective.into(),
        revision: 1,
        device: f.worker.db.identity().id(),
        language: "python".into(),
        license: "Apache-2.0".into(),
        mode: f.rules.mode,
        scheduler: f.rules.scheduler.clone(),
        agreement,
    }))
}

#[tokio::test]
async fn existing_public_policy_keeps_one_listing_without_fresh_consent() -> Result<()> {
    let mut f = Example::new(Mode::Volunteer, false)?;
    let preview = f.authorize(None)?;
    assert!(preview["rules"].get("max_tasks_per_project").is_none());
    f.rules.max_tasks_per_project = 2;
    assert!(
        f.authorize(Some(preview["approval"].as_str().unwrap().into()))
            .is_err()
    );
    for invalid in [0, 33] {
        f.rules.max_tasks_per_project = invalid;
        assert!(f.authorize(None).is_err());
    }
    f.rules.max_tasks_per_project = 1;
    f.enable()?;
    f.submit(json!(&f.packet))?;
    f.replicate()?;
    f.worker.enroll_public(P).await?;
    f.owner.db.append(
        P,
        Action::Cancel {
            task: f.packet.listing.value.task.clone(),
            round: 0,
        },
    )?;
    let offer = next_task(&f, "capacity", None)?;
    let packet = f.owner.public_work(Request::Issue { offer })?;
    f.replicate()?;
    assert!(f.submit(packet).is_err());
    let saved = Public::load(&f.worker.db)?;
    assert_eq!(saved.entries[P].listing.hash(), f.packet.listing.hash());
    assert!(saved.entries[P].previous.is_empty());
    Ok(())
}

#[tokio::test]
async fn bounded_public_followup_rechecks_scope_and_preserves_paid_history() -> Result<()> {
    let mut f = Example::new(Mode::Funded, false)?;
    f.restart_publisher().await?;
    f.restart_with_peer().await?;
    rewards::tests::pair_disposable(&f.worker)?;
    f.rules.max_tasks_per_project = 2;
    f.rules.watch_permits = true;
    f.rules.sources.push(f.source(f.worker.db.identity().id())?);
    f.enable()?;
    let first = f.queue()?;
    let mut after = Map::new();
    assert!(f.worker.pull_public(0, &mut after).await?);
    assert!(!f.worker.pull_public(0, &mut after).await?);
    assert!(after.is_empty());
    f.replicate()?;
    f.worker.enroll_public(P).await?;
    f.worker.restore_public_scheduler(P)?;
    let first_dir = f.permit_dir()?;
    let original = Queue::load(&f.worker.db)?.conditions.holds[&target(P, O)].clone();
    f.owner.public_work(Request::Withdraw {
        listing: first["id"].as_str().unwrap().into(),
    })?;
    let offer = next_task(&f, "capacity", Some(digest(&id())))?;
    let second = f.owner.public_work(Request::Issue {
        offer: offer.clone(),
    })?;
    f.replicate()?;
    // A publisher changing its outbox alone cannot replace a live job.
    assert!(f.submit(second.clone()).is_err());
    f.owner.db.append(
        P,
        Action::Cancel {
            task: f.packet.listing.value.task.clone(),
            round: 0,
        },
    )?;
    assert!(f.submit(second.clone()).is_err());
    f.replicate()?;
    let mut replay = offer.clone();
    replay.agreement = f.packet.listing.value.agreement.clone();
    let reused = f.owner.public_work(Request::Issue { offer: replay })?;
    assert!(f.submit(reused).is_err());
    let queued = f.owner.public_work(Request::Queue { offer })?;
    // The project quota is already full. Its remaining task slot is still usable.
    assert!(f.worker.pull_public(0, &mut after).await?);
    assert!(f.worker.state.lock().farm.grants.is_empty());
    assert!(f.submit(json!(&f.packet)).is_err());
    f.restart_with_peer().await?;
    f.worker.pressure(health());
    f.worker.enroll_public(P).await?;
    f.worker.restore_public_scheduler(P)?;
    assert_ne!(f.permit_dir()?, first_dir);
    let saved = Queue::load(&f.worker.db)?;
    let entry = &saved.public.entries[P];
    assert_eq!(entry.previous.len(), 1);
    assert_eq!(entry.previous[0].listing, first["id"]);
    assert_eq!(entry.listing.hash(), queued["id"]);
    assert!(saved.conditions.holds[&target(P, O)] == original);
    assert!(saved.conditions.holds.contains_key(&target(P, "capacity")));
    let mut job = f.job()?;
    job.task = Some(entry.listing.value.task.clone());
    assert!(!f.accepts(&job)?);
    assert_eq!(
        f.worker.public_work(Request::Status)?["projects"][0]["listings_received"],
        2
    );
    f.owner.db.append(
        P,
        Action::Cancel {
            task: entry.listing.value.task.clone(),
            round: 0,
        },
    )?;
    let third = next_task(&f, "gates", Some(digest(&id())))?;
    let packet = f.owner.public_work(Request::Issue { offer: third })?;
    f.replicate()?;
    assert!(f.submit(packet).is_err());
    assert_eq!(
        Public::load(&f.worker.db)?.entries[P].listing.hash(),
        queued["id"]
    );
    f.worker.peer.as_ref().unwrap().close().await?;
    f.owner.peer.as_ref().unwrap().close().await?;
    Ok(())
}

#[tokio::test]
async fn private_peer_pickup_survives_restart_and_preserves_the_funded_hold() -> Result<()> {
    let mut f = Example::new(Mode::Funded, false)?;
    f.restart_publisher().await?;
    let queued = f.queue()?;
    assert_eq!(queued["duplicate"], false);
    assert_eq!(f.queue()?["id"], queued["id"]);
    assert_eq!(f.queue()?["duplicate"], true);
    assert!(queued.get("invite").is_none() && queued.get("ticket").is_none());
    f.restart_publisher().await?;
    assert_eq!(
        f.owner.public_work(Request::Outbox)?["listings"][0]["id"],
        queued["id"]
    );
    f.restart_with_peer().await?;
    rewards::tests::pair_disposable(&f.worker)?;
    let preview = f.authorize(None)?;
    let source = f.source(f.worker.db.identity().id())?;
    f.rules.sources.push(source);
    assert!(
        f.authorize(Some(preview["approval"].as_str().unwrap().into()))
            .is_err()
    );
    let approved = f.enable()?;
    f.restart_with_peer().await?;
    let mut after = Map::new();
    let dir = f.worker.home.join(approved["inbox"].as_str().unwrap());
    assert!(f.worker.db.projects()?.is_empty());
    assert!(f.worker.pull_public(0, &mut after).await?);
    assert!(std::fs::read_dir(dir)?.next().is_none());
    assert!(!f.worker.pull_public(0, &mut after).await?);
    let saved = Public::load(&f.worker.db)?;
    assert_eq!(saved.entries.len(), 1);
    assert_eq!(queued["id"], saved.entries[P].listing.hash());
    assert!(!saved.entries[P].enrolled);
    let peer = f.worker.peer.as_ref().unwrap();
    let contacts = peer.contacts(P)?;
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].addr, f.owner.peer.as_ref().unwrap().addr());
    f.worker.sync_one(&contacts[0]).await?;
    f.worker.pressure(health());
    f.worker.enroll_public(P).await?;
    f.worker.restore_public_scheduler(P)?;
    assert!(!f.accepts(&f.job()?)?);
    assert!(
        Queue::load(&f.worker.db)?
            .conditions
            .holds
            .contains_key(&target(P, O))
    );
    assert!(f.worker.state.lock().jobs.is_empty());
    peer.close().await?;
    f.owner.peer.as_ref().unwrap().close().await?;
    Ok(())
}

#[tokio::test]
async fn private_peer_pickup_rejects_unsigned_sources_wrong_recipients_and_revocation() -> Result<()>
{
    let mut f = Example::new(Mode::Volunteer, false)?;
    f.restart_publisher().await?;
    f.restart_with_peer().await?;
    let publisher = f.owner.peer.as_ref().unwrap();
    let queued = f.queue()?;
    let pin = f.source(f.worker.db.identity().id())?;
    let mut unsigned = pin.clone();
    unsigned.signature.clear();
    f.rules.sources = vec![unsigned];
    assert!(f.authorize(None).is_err());
    let other = Store::open(f._dir.path().join("other"), Identity::generate())?;
    let wrong = f.source(other.identity().id())?;
    f.rules.sources = vec![wrong.clone()];
    assert!(f.authorize(None).is_err());
    let outsider = Peer::loopback(other, 0).await?;
    assert!(
        outsider
            .fetch_offer(&pin, None, BTreeSet::new())
            .await
            .is_err()
    );
    assert!(
        outsider
            .fetch_offer(&wrong, None, BTreeSet::new())
            .await?
            .is_none()
    );
    outsider.close().await?;
    f.rules.sources = vec![pin.clone(), pin.clone()];
    assert!(f.authorize(None).is_err());
    f.rules.sources = vec![pin];
    f.enable()?;
    let mut after = Map::new();
    f.worker.public_work(Request::Pause)?;
    assert!(!f.worker.pull_public(0, &mut after).await?);
    f.worker.public_work(Request::Resume)?;
    f.owner.public_work(Request::Withdraw {
        listing: queued["id"].as_str().unwrap().to_owned(),
    })?;
    assert!(!f.worker.pull_public(0, &mut after).await?);
    f.queue()?;
    f.owner.db.revoke(P, &f.worker.db.identity().id())?;
    assert!(!f.worker.pull_public(0, &mut after).await?);
    assert!(f.worker.db.projects()?.is_empty());
    assert!(Public::load(&f.worker.db)?.entries.is_empty());

    // A recovery copy can preserve history without re-advertising a queue.
    let backup = f._dir.path().join("recovery");
    f.owner.db.backup(&backup)?;
    let recovered = Store::open_backup(&backup, f.owner.db.identity().clone())?;
    assert!(recovered.local::<Value>(delivery::OUTBOX)?.is_some());
    recovered.prepare_restore()?;
    assert!(recovered.local::<Value>(delivery::OUTBOX)?.is_none());
    let hardware = f
        .owner
        .db
        .local::<Value>("machine/profile/v1")?
        .context("missing hardware")?;
    f.owner
        .db
        .record_hardware_change("machine/profile/v1", &hardware, true)?;
    assert!(f.owner.db.local::<Value>(delivery::OUTBOX)?.is_none());
    f.worker.peer.as_ref().unwrap().close().await?;
    publisher.close().await?;
    Ok(())
}

#[tokio::test]
async fn restart_retries_the_committed_contact_without_releasing_paid_work() -> Result<()> {
    let mut f = Example::new(Mode::Funded, false)?;
    f.restart_with_peer().await?;
    rewards::tests::pair_disposable(&f.worker)?;
    f.enable()?;
    let source = Peer::loopback(f.owner.db.clone(), 0).await?;
    let ticket = source.address(P).to_ticket()?;
    f.packet.ticket = Some(f.owner.db.identity().sign(CONTACT, ticket.clone()));

    // Make just the local contact book unavailable. Membership and the
    // signed route must be recoverable even if delivery is never repeated.
    let book = format!("contacts/{P}");
    f.worker.db.set_local(&book, &json!("unavailable"))?;
    assert!(f.submit(json!(&f.packet)).is_err());
    let public = Public::load(&f.worker.db)?;
    let policy = public.policy(now()).unwrap();
    assert!(matches!(&public.entries[P].contact, Contact::Pending(s) if s.value == ticket));
    assert!(!public.status().to_string().contains(&ticket));
    assert!(!f.worker.settings().projects.contains_key(P));
    f.worker.db.remove_local(&book)?;
    f.worker.public_work(Request::Pause)?;

    f.restart_with_peer().await?;
    let peer = f.worker.peer.as_ref().unwrap();
    assert!(
        std::fs::read_dir(f.worker.home.join(folder(policy)))?
            .next()
            .is_none()
    );
    f.worker.scan_public(policy)?;
    assert!(peer.contacts(P)?.is_empty());
    f.worker.public_work(Request::Resume)?;
    f.worker.state.lock().settings.max_tokens -= 1;
    f.worker.scan_public(policy)?;
    assert!(peer.contacts(P)?.is_empty());
    f.worker.state.lock().settings.max_tokens += 1;
    f.worker.scan_public(policy)?;
    let contacts = peer.contacts(P)?;
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].addr, source.addr());
    assert!(matches!(
        Public::load(&f.worker.db)?.entries[P].contact,
        Contact::Installed
    ));
    assert_eq!(f.submit(json!(&f.packet))?["duplicate"], true);

    // Pull the source through the recovered contact. Recovery neither
    // authorizes a new permit nor quietly turns this into volunteer work.
    f.worker.sync_one(&contacts[0]).await?;
    f.worker.pressure(health());
    f.worker.enroll_public(P).await?;
    f.worker.restore_public_scheduler(P)?;
    assert_eq!(f.submit(json!(&f.packet))?["duplicate"], true);
    assert!(!f.accepts(&f.job()?)?);
    f.restart_with_peer().await?;
    f.worker.restore_public_scheduler(P)?;
    assert_eq!(f.worker.peer.as_ref().unwrap().contacts(P)?.len(), 1);
    assert_eq!(f.worker.db.projects()?, vec![P.to_owned()]);
    let queue = Queue::load(&f.worker.db)?;
    assert_eq!(queue.conditions.holds.len(), 1);
    assert!(queue.conditions.holds.contains_key(&target(P, O)));
    assert!(!f.accepts(&f.job()?)?);
    assert!(f.worker.state.lock().jobs.is_empty());
    f.worker.peer.as_ref().unwrap().close().await?;
    source.close().await?;
    Ok(())
}

#[tokio::test]
async fn duplicate_delivery_repairs_a_missing_route_without_overwriting_manual_pairing()
-> Result<()> {
    let mut f = Example::new(Mode::Volunteer, false)?;
    f.enable()?;
    f.submit(json!(&f.packet))?;
    // Upgrade an earlier offline membership that had no contact field.
    let mut legacy = f.worker.db.local::<Value>(RECORDS)?.unwrap();
    legacy[P].as_object_mut().unwrap().remove("contact");
    f.worker.db.set_local(RECORDS, &legacy)?;
    f.restart_with_peer().await?;
    let peer = f.worker.peer.as_ref().unwrap();
    let source = Peer::loopback(f.owner.db.clone(), 0).await?;
    let current = source.address(P);
    let public = Public::load(&f.worker.db)?;
    let policy = public.policy(now()).unwrap();
    assert!(matches!(public.entries[P].contact, Contact::Missing));
    let mut older = source.address(P);
    let port = current.addr.ip_addrs().next().unwrap().port();
    older.addr.addrs.clear();
    older.addr = older.addr.with_ip_addr(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        if port == 1 { 2 } else { 1 },
    )));
    let route = older.to_ticket()?;
    f.packet.ticket = Some(f.worker.db.identity().sign(CONTACT, route.clone()));
    assert!(f.submit(json!(&f.packet)).is_err());
    f.packet.ticket = Some(
        f.owner
            .db
            .identity()
            .sign(CONTACT, source.address("other").to_ticket()?),
    );
    assert!(f.submit(json!(&f.packet)).is_err());
    assert!(peer.contacts(P)?.is_empty());
    assert!(peer.pair_if_absent(&older, &"00".repeat(32)).is_err());
    assert!(peer.contacts(P)?.is_empty());

    // A manually paired route wins even when the old signed delivery
    // arrives later through the unattended inbox.
    peer.pair(&current)?;
    f.packet.ticket = Some(f.owner.db.identity().sign(CONTACT, route));
    let file = f
        .worker
        .home
        .join(folder(policy))
        .join(format!("{}.offer.json", f.packet.listing.hash()));
    kithrail_store::save_private(&file, serde_json::to_vec(&f.packet)?.as_slice())?;
    f.worker.scan_public(policy)?;
    f.worker.scan_public(policy)?;
    let after = Public::load(&f.worker.db)?;
    assert!(matches!(after.entries[P].contact, Contact::Installed));
    assert_eq!(after.entries[P].accepted_at, public.entries[P].accepted_at);
    assert_eq!(after.entries.len(), 1);
    assert!(!after.entries[P].enrolled);
    let contacts = peer.contacts(P)?;
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].addr, current.addr);
    assert!(f.worker.state.lock().jobs.is_empty());
    peer.close().await?;
    source.close().await?;
    Ok(())
}

#[tokio::test]
async fn funded_public_assignment_requires_the_signed_permit_and_never_falls_back() -> Result<()> {
    let f = Example::new(Mode::Funded, false)?;
    let rt = &f.worker;
    assert!(f.authorize(None).is_err());
    rewards::tests::pair_disposable(rt)?;
    f.enable()?;
    f.submit(json!(&f.packet))?;
    f.replicate()?;
    rt.enroll_public(P).await?;
    let job = f.job()?;
    assert!(!f.accepts(&job)?);
    let key = target(P, O);
    assert!(Queue::load(&rt.db)?.conditions.holds.contains_key(&key));
    rt.restore_public_scheduler(P)?;
    assert!(rt.state.lock().farm.grants[P].inbox.is_none());
    let binding = rt.public_work(Request::Binding { project: P.into() })?;
    let base = binding["base_scope"].as_str().unwrap();
    assert_eq!(binding["listing"], json!(f.packet.listing));
    let mut raw = rt.farm_request(crate::farm::Request::Inspect {
        project: P.into(),
        objective: O.into(),
        agent: f.agent.clone(),
        kind: Kind::Implement,
        mode: Mode::Funded,
        binding: false,
        objective_witness: false,
        guided_delivery: false,
    })?;
    let agreement = f.packet.listing.value.agreement.as_ref().unwrap();
    assert_eq!(
        raw["scope"],
        permit_scope(base, &f.packet.listing, agreement)
    );
    raw["issued_at"] = json!(now());
    raw["expires_at"] = json!(now() + 300);
    raw["nonce"] = json!(digest(&id()));
    let submit = |data: Value| -> Result<Value> {
        let permit = f
            .scheduler
            .sign(DOMAIN, serde_json::from_value::<Permit>(data)?);
        rt.farm_request(crate::farm::Request::Submit {
            permit: Box::new(permit),
        })
    };
    let mut other = raw.clone();
    other["scope"] = json!(base);
    assert!(submit(other).is_err());
    assert!(!f.accepts(&job)?);
    submit(raw.clone())?;
    assert!(f.accepts(&job)?);
    assert!(submit(raw).is_err());
    rt.public_work(Request::Pause)?;
    assert!(!f.accepts(&job)?);
    rt.public_work(Request::Resume)?;
    assert!(!f.accepts(&job)?);
    rt.public_work(Request::Revoke { project: None })?;
    assert!(!f.accepts(&job)?);
    let after = Queue::load(&rt.db)?;
    assert!(after.conditions.holds.contains_key(&key));
    assert!(!after.accepts(&rt.db.view(P)?, &job));
    Ok(())
}

fn stage_lease(dir: &Path, signed: &Signed<Permit>) -> Result<std::path::PathBuf> {
    let path = dir.join(format!("{}.lease.json", signed.value.nonce));
    kithrail_store::save_private(&path, serde_json::to_vec(signed)?.as_slice())?;
    Ok(path)
}

#[tokio::test]
async fn scheduled_public_volunteer_requires_consent_and_a_fresh_wallet_free_permit() -> Result<()>
{
    let mut f = Example::new(Mode::Volunteer, false)?;
    f.worker.rewards(rewards::RewardRequest::Disable)?;
    let direct = json!(&f.packet);
    let preview = f.authorize(None)?;
    f.rules.scheduler = Some(f.scheduler.id());
    f.rules.watch_permits = true;
    assert!(
        f.authorize(Some(preview["approval"].as_str().unwrap().into()))
            .is_err()
    );
    let scheduled = f.authorize(None)?;
    assert_eq!(scheduled["register_for_payment"], false);
    assert!(scheduled["pairing"].is_null());
    assert_eq!(scheduled["permit_pickup"]["enabled"], true);
    assert_eq!(scheduled["permit_pickup"]["financial_signatures"], false);
    f.enable()?;
    assert!(f.submit(direct).is_err());

    let offer = Offer {
        project: P.into(),
        objective: O.into(),
        revision: 1,
        device: f.worker.db.identity().id(),
        language: "python".into(),
        license: "Apache-2.0".into(),
        mode: Mode::Volunteer,
        scheduler: f.rules.scheduler.clone(),
        agreement: None,
    };
    for bad in [
        Offer {
            scheduler: Some(f.owner.db.identity().id()),
            ..offer.clone()
        },
        Offer {
            scheduler: Some(f.worker.db.identity().id()),
            ..offer.clone()
        },
        Offer {
            agreement: Some("11".repeat(32)),
            ..offer.clone()
        },
    ] {
        assert!(
            f.owner
                .public_work(Request::Issue {
                    offer: Box::new(bad)
                })
                .is_err()
        );
    }
    f.packet = serde_json::from_value(f.owner.public_work(Request::Issue {
        offer: Box::new(offer),
    })?)?;
    f.submit(json!(&f.packet))?;
    f.replicate()?;
    f.worker.pressure(health());
    f.worker.enroll_public(P).await?;
    let job = f.job()?;
    assert!(!f.accepts(&job)?);
    assert_eq!(
        f.worker.public_work(Request::Status)?["projects"][0]["status"],
        "permit_required"
    );
    let saved = Queue::load(&f.worker.db)?;
    assert!(saved.conditions.holds[&target(P, O)].mode == Mode::Volunteer);
    assert!(!saved.accepts(&f.worker.db.view(P)?, &job));

    f.worker.restore_public_scheduler(P)?;
    let binding = f
        .worker
        .public_work(Request::Binding { project: P.into() })?;
    assert_eq!(binding["listing"], json!(&f.packet.listing));
    let base = binding["base_scope"].as_str().unwrap();
    let permit = f.lease()?;
    assert_eq!(
        permit.value.scope,
        digest(&("public-volunteer-permit/v1", base, f.packet.listing.hash()))
    );
    let dir = f.permit_dir()?;
    let mut unbound = f.lease()?.value;
    unbound.scope = base.to_owned();
    let mut paid = f.lease()?.value;
    paid.mode = Mode::Funded;
    for altered in [unbound, paid] {
        let bad = stage_lease(&dir, &f.scheduler.sign(DOMAIN, altered))?;
        f.worker.poll_inboxes()?;
        assert!(bad.with_extension("rejected").is_file() && !f.accepts(&job)?);
    }
    stage_lease(&dir, &permit)?;
    f.worker.poll_inboxes()?;
    assert!(f.accepts(&job)?);
    let view = f.worker.db.view(P)?;
    assert!(f.worker.state.lock().farm.excludes_issuance(&view, &job));
    f.restart_with_peer().await?;
    f.worker.restore_public_scheduler(P)?;
    let new_dir = f.permit_dir()?;
    assert_ne!(dir, new_dir);
    let reused = stage_lease(&new_dir, &permit)?;
    f.worker.poll_inboxes()?;
    assert!(reused.with_extension("rejected").is_file() && !f.accepts(&f.job()?)?);
    stage_lease(&new_dir, &f.lease()?)?;
    f.worker.poll_inboxes()?;
    assert!(f.accepts(&f.job()?)?);
    f.worker
        .farm_request(crate::farm::Request::Revoke { project: P.into() })?;
    assert!(!f.accepts(&f.job()?)? && f.worker.restore_public_scheduler(P).is_err());
    assert_eq!(f.worker.reward_status()?["state"], "disabled");
    f.worker.peer.as_ref().unwrap().close().await?;
    Ok(())
}

#[tokio::test]
async fn public_permit_inbox_rotates_on_pause_and_restart_and_rejects_reuse() -> Result<()> {
    let mut f = Example::watched(Mode::Funded).await?;
    let first = f.permit_dir()?;
    let job = f.job()?;
    assert!(!f.accepts(&job)?);
    let foreign = Identity::generate().sign(DOMAIN, f.lease()?.value);
    let wrong = stage_lease(&first, &foreign)?;
    let stopped = f.lease()?;
    let before = stage_lease(&first, &stopped)?;
    kithrail_store::save_private(
        &first.join(format!("{}.stop", stopped.value.nonce)),
        std::io::empty(),
    )?;
    f.worker.poll_inboxes()?;
    assert!(wrong.with_extension("rejected").is_file());
    assert!(before.with_extension("rejected").is_file());
    assert!(!f.accepts(&job)?);
    let delayed = f.lease()?;
    let lease = f.lease()?;
    let delivered = stage_lease(&first, &lease)?;
    f.worker.poll_inboxes()?;
    assert!(!delivered.try_exists()? && f.accepts(&job)?);
    f.worker
        .state
        .lock()
        .jobs
        .insert(job.key.clone(), job.clone());
    f.worker.public_work(Request::Pause)?;
    assert!(job.token.is_cancelled());
    f.worker.state.lock().jobs.clear();
    assert!(f.worker.restore_public_scheduler(P).is_err());
    let leftover = stage_lease(&first, &delayed)?;
    f.worker.public_work(Request::Resume)?;
    f.worker.restore_public_scheduler(P)?;
    let resumed = f.permit_dir()?;
    assert_ne!(first, resumed);
    let old_scope = stage_lease(&resumed, &delayed)?;
    f.worker.poll_inboxes()?;
    assert!(leftover.is_file() && old_scope.with_extension("rejected").is_file());
    assert!(!f.accepts(&f.job()?)?);

    // A crash with an undelivered message must retire the old directory.
    // Even a newly signed, correctly scoped permit cannot reuse a receipt.
    let crash = stage_lease(&resumed, &f.lease()?)?;
    f.restart_with_peer().await?;
    f.worker.restore_public_scheduler(P)?;
    let restored = f.permit_dir()?;
    assert_ne!(resumed, restored);
    let mut reused = f.lease()?.value;
    reused.nonce = lease.value.nonce.clone();
    let retry = stage_lease(&restored, &f.scheduler.sign(DOMAIN, reused))?;
    f.worker.poll_inboxes()?;
    assert!(crash.is_file() && retry.with_extension("rejected").is_file());
    assert!(!f.accepts(&f.job()?)?);
    let approved = f.lease()?;
    stage_lease(&restored, &approved)?;
    f.worker.poll_inboxes()?;
    assert!(f.accepts(&f.job()?)?);
    let durable = Queue::load(&f.worker.db)?;
    assert_eq!(durable.conditions.holds.len(), 1);
    for valid in [&lease, &approved] {
        assert_eq!(
            durable.conditions.used.get(valid.value.nonce()),
            Some(&valid.value.expires_at)
        );
    }
    assert_eq!(
        f.worker.farm_request(crate::farm::Request::Status)?["grants"][0]["inbox"]["accepted"],
        1
    );
    f.worker.peer.as_ref().unwrap().close().await?;
    Ok(())
}

#[tokio::test]
async fn unreadable_live_controls_pause_public_pickup_without_dropping_reward_holds() -> Result<()>
{
    let f = Example::watched(Mode::Reward).await?;
    let folder = f.permit_dir()?;
    let lease = f.lease()?;
    stage_lease(&folder, &lease)?;
    f.worker.poll_inboxes()?;
    assert!(f.accepts(&f.job()?)?);
    let stop = folder.join(format!("{}.stop", lease.value.nonce));
    kithrail_store::save_private(&stop, b"unexpected".as_slice())?;
    f.worker.poll_inboxes()?;
    assert!(stop.is_file());
    assert!(!f.accepts(&f.job()?)?);
    assert!(f.worker.restore_public_scheduler(P).is_err());
    let durable = Queue::load(&f.worker.db)?;
    assert!(durable.public.consent.paused);
    assert!(durable.conditions.holds[&target(P, O)].mode == Mode::Reward);
    assert!(durable.conditions.used.contains_key(lease.value.nonce()));
    f.worker.public_work(Request::Resume)?;
    f.worker.restore_public_scheduler(P)?;
    assert_ne!(f.permit_dir()?, folder);
    assert!(!f.accepts(&f.job()?)?);
    Ok(())
}

struct Local(Binding, std::sync::atomic::AtomicUsize);

impl Local {
    fn calls(&self) -> usize {
        self.1.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn attach(self: &Arc<Self>, rt: &Runtime) {
        rt.state
            .lock()
            .adapters
            .insert("local".into(), self.clone());
    }
}

#[async_trait::async_trait]
impl Provider for Local {
    fn binding(&self) -> &Binding {
        &self.0
    }
    async fn generate(&self, p: &Prompt, _: &CancellationToken, _: Stream) -> Result<Completion> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ensure!(
            p.prompt.contains("boarding.py") && p.prompt.contains("seats_free"),
            "missing scoped source"
        );
        let content = "def can_board(train_station, passenger_station, stopped, doors_open, seats_free):\n    return train_station == passenger_station and stopped and doors_open and seats_free > 0\n";
        let summary = "Require open doors and a free seat for boarding";
        Ok(Completion {
            text: json!({"content":content,"summary":summary}).to_string(),
            input: 60,
            output: 90,
            millis: 20,
            peak_mib: 0,
        })
    }
}

impl Example {
    fn admit_scheduled_guest(&self, local: &Local, queued: &Value) -> Result<Signed<Permit>> {
        let rt = &self.worker;
        let dir = self.permit_dir()?;
        let blocked = || -> Result<()> {
            rt.pressure(health());
            assert!(!self.accepts(&self.job()?)?);
            rt.dispatch()?;
            assert!(rt.state.lock().jobs.is_empty());
            let v = rt.db.view(P)?;
            assert!(v.attempts.is_empty() && v.candidates.is_empty());
            assert_eq!(local.calls(), 0);
            let saved = Queue::load(&rt.db)?;
            assert!(saved.conditions.holds[&target(P, O)].mode == self.rules.mode);
            assert!(saved.conditions.used.is_empty());
            Ok(())
        };
        blocked()?;
        let foreign = Identity::generate().sign(DOMAIN, self.lease()?.value);
        let rejected = stage_lease(&dir, &foreign)?;
        rt.poll_inboxes()?;
        assert!(rejected.with_extension("rejected").is_file());
        blocked()?;

        // Inspect the actual authorized listing before issuing a permit.
        let binding = rt.public_work(Request::Binding { project: P.into() })?;
        assert_eq!(binding["listing"], queued["listing"]);
        let saved = Public::load(&rt.db)?;
        let listing = &saved.entries[P].listing;
        let base = binding["base_scope"].as_str().context("missing scope")?;
        let expected = match (self.rules.mode, listing.value.agreement.as_deref()) {
            (Mode::Funded, Some(agreement)) => permit_scope(base, listing, agreement),
            (Mode::Volunteer, None) => {
                digest(&("public-volunteer-permit/v1", base, listing.hash()))
            }
            _ => anyhow::bail!("incorrect permit terms"),
        };
        let signed = self.lease()?;
        assert_eq!(signed.value.scope, expected);
        assert_eq!(signed.value.agent, self.agent);
        assert!(signed.value.mode == self.rules.mode && signed.value.kind == Kind::Implement);
        let path = stage_lease(&dir, &signed)?;
        rt.poll_inboxes()?;
        assert!(!path.try_exists()? && self.accepts(&self.job()?)?);
        let status = rt.farm_request(crate::farm::Request::Status)?;
        assert_eq!(status["grants"][0]["inbox"]["accepted"], 1);
        assert_eq!(status["active"][0]["id"], signed.value.nonce());
        Ok(signed)
    }

    fn guest_candidate(&self) -> Result<Id> {
        let rt = &self.worker;
        let v = rt.db.view(P)?;
        ensure!(
            v.candidates.len() == 1,
            "expected a single signed candidate. Local activity {:?}",
            rt.state
                .lock()
                .feed
                .iter()
                .map(|a| a.message.clone())
                .collect::<Vec<_>>()
        );
        let c = v.candidates.values().next().unwrap();
        let change = rt.load_change(&v, c)?;
        ensure!(
            change.summary.contains("open doors") && c.checks.is_empty(),
            "expected a proposal awaiting independent checks"
        );
        assert_eq!(v.attempts.len(), 1);
        assert_eq!(v.attempts[&c.attempt].agent, self.agent);
        assert_eq!(c.task, self.packet.listing.value.task);
        assert!(c.authors.contains(&self.agent) && c.reviews.is_empty());
        assert!(!c.published && c.receipts.is_empty() && v.publication_order.is_empty());
        assert!(v.tasks[&c.task].accepted.is_none());
        assert!(
            rt.rewards(crate::RewardRequest::Receipt {
                project: P.into(),
                candidate: c.id.clone(),
                agent: self.agent.clone(),
                kind: None,
                contribution: None,
            })
            .is_err()
        );
        assert!(std::fs::read_dir(rt.home.join("guests"))?.next().is_none());
        Ok(c.id.clone())
    }

    async fn reopen_scheduled_guest(
        &mut self,
        local: &Arc<Local>,
        candidate: &str,
        permit: &Signed<Permit>,
        first: &Path,
    ) -> Result<()> {
        let calls = local.calls();
        self.restart_with_peer().await?;
        let rt = &self.worker;
        local.attach(rt);
        let expected = if self.rules.mode == Mode::Funded {
            "paired"
        } else {
            "disabled"
        };
        assert_eq!(rt.reward_status()?["state"], expected);
        let stored = Queue::load(&rt.db)?;
        assert_eq!(stored.conditions.holds.len(), 1);
        let hold = &stored.conditions.holds[&target(P, O)];
        assert!(hold.mode == self.rules.mode);
        assert_eq!(
            hold.revision,
            Some(digest(&("farm-accepted-lease/v1", &permit.value)))
        );
        assert_eq!(
            stored.conditions.used.get(permit.value.nonce()),
            Some(&permit.value.expires_at)
        );
        assert!(rt.state.lock().farm.active.is_empty());
        rt.restore_public_scheduler(P)?;
        let next = self.permit_dir()?;
        assert_ne!(first, next.as_path());
        // Re-sign for the new grant. Only the consumed nonce is stale.
        let mut replay = self.lease()?.value;
        assert_ne!(replay.scope, permit.value.scope);
        replay.nonce.clone_from(&permit.value.nonce);
        let retry = stage_lease(&next, &self.scheduler.sign(DOMAIN, replay))?;
        rt.poll_inboxes()?;
        assert!(retry.with_extension("rejected").is_file());
        assert!(rt.state.lock().farm.active.is_empty());
        assert!(!self.accepts(&self.job()?)?);
        rt.dispatch()?;
        assert!(rt.state.lock().jobs.is_empty());
        assert_eq!(local.calls(), calls);
        assert_eq!(self.guest_candidate()?, candidate);
        Ok(())
    }
}

async fn public_guest_route(f: &mut Example) -> Result<()> {
    let funded = f.rules.mode == Mode::Funded;
    let scheduled = f.rules.scheduler.is_some();
    let queued = if scheduled {
        f.restart_publisher().await?;
        f.restart_with_peer().await?;
        if funded {
            rewards::tests::pair_disposable(&f.worker)?;
        } else {
            f.worker.rewards(rewards::RewardRequest::Disable)?;
        }
        f.rules.watch_permits = true;
        let source = f.source(f.worker.db.identity().id())?;
        f.rules.sources.push(source);
        Some(f.queue()?)
    } else {
        None
    };
    let rt = &f.worker;
    assert!(rt.db.projects()?.is_empty());
    let preview = f.enable()?;
    let inbox = rt.home.join(preview["inbox"].as_str().unwrap());
    if !scheduled {
        let path = inbox.join(format!("{}.offer.json", f.packet.listing.hash()));
        kithrail_store::save_private(&path, serde_json::to_vec(&f.packet)?.as_slice())?;
    }
    let watcher = tokio::spawn(rt.clone().watch_public());
    let sources = tokio::spawn(rt.clone().watch_offer_sources());
    let result = tokio::time::timeout(Duration::from_secs(90), async {
        while !rt.db.projects()?.iter().any(|p| p == P) {
            rt.pressure(health());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if let Some(queued) = &queued {
            // The source watcher installs the authenticated route. No offer
            // file or pre-existing membership is supplied to the recipient.
            assert_eq!(
                queued["id"],
                rt.state.lock().farm.public.entries[P].listing.hash()
            );
            assert!(std::fs::read_dir(&inbox)?.next().is_none());
            let contacts = rt.peer.as_ref().unwrap().contacts(P)?;
            assert_eq!(contacts.len(), 1);
            assert_eq!(contacts[0].addr, f.owner.peer.as_ref().unwrap().addr());
            rt.sync_one(&contacts[0]).await?;
        } else {
            f.replicate()?;
        }
        while !rt.settings().projects.contains_key(P)
            || (scheduled && !rt.state.lock().farm.grants.contains_key(P))
        {
            rt.pressure(health());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let local = Arc::new(Local(
            rt.settings().bindings["local"].clone(),
            Default::default(),
        ));
        local.attach(rt);
        let lease = match &queued {
            Some(q) => Some((f.admit_scheduled_guest(&local, q)?, f.permit_dir()?)),
            None => None,
        };
        rt.pressure(health());
        let job = f.job()?;
        assert!(f.accepts(&job)?);
        let v = rt.db.view(P)?;
        assert!(rt.state.lock().farm.excludes_issuance(&v, &job));
        rt.dispatch()?;
        while !rt.state.lock().jobs.is_empty() {
            rt.pressure(health());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let candidate = f.guest_candidate()?;
        assert!(local.calls() > 0);
        let owner = &f.owner.db;
        if scheduled {
            assert_eq!(
                rt.reward_status()?["state"],
                if funded { "paired" } else { "disabled" }
            );
            f.owner
                .sync_one(&rt.peer.as_ref().unwrap().address(P))
                .await?;
        } else {
            assert_eq!(rt.reward_status()?["state"], "unanswered");
            owner.ingest(P, &rt.db.records(P, &rt.db.record_ids(P)?)?)?;
        }
        let received = owner.view(P)?;
        assert_eq!(received.candidates.len(), 1);
        assert!(
            received.candidates.contains_key(&candidate) && received.publication_order.is_empty()
        );
        if scheduled {
            let change = f
                .owner
                .load_change(&received, &received.candidates[&candidate])?;
            assert!(change.summary.contains("open doors"));
        }
        Ok::<_, anyhow::Error>((candidate, lease, local))
    })
    .await;
    rt.stop.cancel();
    watcher.await?;
    sources.await?;
    let (candidate, lease, local) = result.context("public guest pickup timed out")??;
    if let Some((permit, first)) = lease {
        f.reopen_scheduled_guest(&local, &candidate, &permit, &first)
            .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires an isolated Linux guest with Python and protected input monitoring"]
async fn signed_public_inbox_enrolls_and_submits_in_a_private_guest() -> Result<()> {
    for (mode, scheduled) in [
        (Mode::Volunteer, false),
        (Mode::Volunteer, true),
        (Mode::Funded, true),
    ] {
        let mut f = Example::new(mode, true)?;
        if scheduled && mode == Mode::Volunteer {
            f.rules.scheduler = Some(f.scheduler.id());
            f.packet = serde_json::from_value(f.owner.public_work(Request::Issue {
                offer: Box::new(Offer {
                    project: P.into(),
                    objective: O.into(),
                    revision: 1,
                    device: f.worker.db.identity().id(),
                    language: "python".into(),
                    license: "Apache-2.0".into(),
                    mode,
                    scheduler: f.rules.scheduler.clone(),
                    agreement: None,
                }),
            })?)?;
        }
        let result = public_guest_route(&mut f).await;
        for node in [&f.worker, &f.owner] {
            node.stop.cancel();
            if let Some(peer) = &node.peer {
                peer.close().await?;
            }
        }
        result?;
        if !scheduled {
            println!(
                "Volunteer pickup passed. Wallet-free inbox, one signed guest proposal and no publication or reward receipt."
            );
        } else if mode == Mode::Volunteer {
            println!(
                "Scheduled volunteer pickup passed. Authenticated loopback, fresh permit required and one guest proposal. No wallet, payment or publication."
            );
        } else {
            println!(
                "Funded pickup passed. Authenticated loopback, permit required, one signed guest proposal, hold retained after restart and replay refused. No publication or reward receipt."
            );
        }
    }
    Ok(())
}
