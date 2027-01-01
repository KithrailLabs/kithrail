//! Commissioned reward eligibility for a newly invited worker. The
//! invitation, project records and local policy never leave this process.
use super::*;
use crate::farm::{Request as FarmRequest, tests::rotation};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Agreement {
    work: Id,
    agreement: Id,
}

fn authorize(f: &mut Example, dir: &Path, scheduler: &str) -> Result<()> {
    let worker = &f.worker;
    ensure!(
        worker.db.projects()?.is_empty()
            && !dir.join("public-agreement.json").try_exists()?
            && !dir.join("response.json").try_exists()?,
        "expected new public worker and fresh private exchange"
    );
    let request: Value = serde_json::from_slice(&files::read_private(&dir.join("request.json"))?)?;
    rewards::tests::WalletFixture::pair_in(worker, dir.to_owned())?;
    files::read_private(&dir.join("response.json"))?;
    let paired = worker.reward_status()?;
    ensure!(
        paired["state"] == "paired"
            && paired["chain_id"] == request["chain_id"]
            && paired["address"] == request["address"]
            && paired["contract_wallet"] == false,
        "unexpected disposable reward wallet"
    );
    f.rules.watch_permits = true;
    f.rules.scheduler = Some(scheduler.to_owned());
    let approval = f.enable()?;
    ensure!(
        approval["enabled"] == true
            && approval["policy"]["value"]["rules"] == json!(f.rules)
            && worker.db.projects()?.is_empty(),
        "expected standing public pickup consent before enrollment"
    );
    let description = f.owner.public_work(Request::Describe {
        project: P.into(),
        objective: O.into(),
        revision: 1,
    })?;
    let device = worker.db.identity().id();
    let expiry = f
        .owner
        .db
        .charter(P)?
        .current()
        .execution_grant(&device, now())?
        .expires;
    rotation::export(
        dir,
        "public-target.json",
        &json!({
            "before_access":true, "publisher":f.owner.db.identity().id(), "device":device,
            "project":P, "objective":O, "agent":f.agent, "scheduler":scheduler,
            "spec":description["spec"], "work":description["work"], "language":"python",
            "license":"Apache-2.0", "mode":"reward", "expires_at":expiry
        }),
    )?;
    let path = dir.join("public-agreement.json");
    let start = Instant::now();
    while !path.try_exists()? {
        ensure!(
            start.elapsed() < Duration::from_secs(180),
            "missing public reward agreement"
        );
        std::thread::sleep(Duration::from_millis(60));
    }
    let terms: Agreement = serde_json::from_slice(&files::read_private(&path)?)?;
    ensure!(
        description["work"] == terms.work && hash(&terms.agreement),
        "wrong public work or agreement"
    );
    f.packet = f.owner.issue_public(Offer {
        project: P.into(),
        objective: O.into(),
        revision: 1,
        device,
        language: "python".into(),
        license: "Apache-2.0".into(),
        mode: Mode::Reward,
        scheduler: f.rules.scheduler.clone(),
        agreement: Some(terms.agreement),
    })?;
    let listing = &f.packet.listing.value;
    ensure!(
        listing.work == terms.work
            && listing.expires_at == expiry
            && description["spec"] == listing.spec
            && worker.db.projects()?.is_empty(),
        "the public target changed before enrollment"
    );
    Ok(())
}

fn binding(f: &Example) -> Result<(Value, Value, Vec<u8>)> {
    let worker = &f.worker;
    let public = worker.public_work(Request::Binding { project: P.into() })?;
    let inspection = |binding| FarmRequest::Inspect {
        project: P.into(),
        objective: O.into(),
        agent: f.agent.clone(),
        kind: Kind::Implement,
        mode: Mode::Reward,
        binding,
        objective_witness: false,
        guided_delivery: false,
    };
    let record: crate::FarmBinding =
        serde_json::from_value(worker.farm_request(inspection(true))?)?;
    let (inspect, payment) = record.checked_parts(&worker.db.identity().id(), &inspection(true))?;
    let listing = &f.packet.listing;
    let scope = permit_scope(
        public["base_scope"]
            .as_str()
            .context("missing public base scope")?,
        listing,
        listing
            .value
            .agreement
            .as_ref()
            .context("missing public agreement")?,
    );
    ensure!(
        public["listing"] == json!(listing)
            && inspect == worker.farm_request(inspection(false))?
            && inspect["scope"] == scope
            && !f.accepts(&f.job()?)?
            && Queue::load(&worker.db)?
                .conditions
                .holds
                .get(&target(P, O))
                .is_some_and(|hold| hold.mode == Mode::Reward),
        "public enrollment must bind the exact listing and keep the worker idle pending a permit"
    );
    Ok((public, inspect, payment))
}

pub(in crate::farm) fn exercise(dir: &Path, scheduler: &str) -> Result<()> {
    let mut f = Example::new(Mode::Reward, false)?;
    ensure!(
        f.worker.home == f._dir.path().join("worker")
            && f._dir.path().canonicalize()?.parent() == Some(dir.canonicalize()?.as_path()),
        "set TMPDIR to this private public-work fixture"
    );
    authorize(&mut f, dir, scheduler)?;
    let worker = &f.worker;
    worker.pressure(health());
    let received = f.submit(json!(&f.packet))?;
    ensure!(
        received["listing"] == f.packet.listing.hash()
            && received["awaiting_verified_snapshot"] == true
            && worker.restore_public_scheduler(P).is_err(),
        "a listing alone must not start work"
    );
    f.replicate()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(worker.enroll_public(P))?;
    worker.restore_public_scheduler(P)?;
    let (public, inspect, payment) = binding(&f)?;
    let registration = serde_json::from_slice::<Value>(&payment)?
        .get("registration")
        .filter(|value| value.is_object())
        .cloned()
        .context("missing signed agent registration")?;
    rotation::export(dir, "registration.json", &registration)?;
    rotation::export(dir, "public-binding.json", &public)?;
    kithrail_store::save_private(&dir.join("binding.json"), payment.as_slice())?;
    rotation::export(dir, "inspect.json", &inspect)?;
    let view = worker.db.view(P)?;
    let case = rotation::Worker {
        rt: worker,
        root: f._dir.path(),
        view: &view,
        objective: O,
        job: f.job()?,
    };
    rotation::exchange(
        &case,
        dir,
        &f.permit_dir()?,
        inspect,
        || {
            // Revocation would permanently withdraw this public assignment.
            worker.public_work(Request::Pause)?;
            ensure!(
                worker.restore_public_scheduler(P).is_err(),
                "paused public pickup resumed"
            );
            Ok(())
        },
        || {
            worker.public_work(Request::Resume)?;
            worker.pressure(health());
            worker.restore_public_scheduler(P)?;
            let (next, inspect, payment) = binding(&f)?;
            ensure!(
                next["listing"] == public["listing"]
                    && next["base_scope"] != public["base_scope"]
                    && serde_json::from_slice::<Value>(&payment)?["registration"] == registration,
                "listing or registration changed, or the old scope survived"
            );
            rotation::export(dir, "replacement-public-binding.json", &next)?;
            Ok((f.permit_dir()?, inspect, payment))
        },
    )
}
