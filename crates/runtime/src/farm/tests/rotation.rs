//! Opt-in, two-process exercise. Only the independent scheduler writes
//! permits and stops. Only the normal supervised scanner consumes them.
use super::*;

const LIMIT: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(60);

/// Identical live permit and accounting assertions for private and
/// publicly invited workers. Neither fixture starts the eligibility probe.
pub(in crate::farm) struct Worker<'a> {
    pub rt: &'a Runtime,
    pub root: &'a Path,
    pub view: &'a View,
    pub objective: &'a str,
    pub job: Job,
}

pub(in crate::farm) fn export(dir: &Path, name: &str, value: &Value) -> Result<()> {
    kithrail_store::save_private(&dir.join(name), serde_json::to_vec(value)?.as_slice())?;
    Ok(())
}

fn wait_for(
    dir: &Path,
    name: &str,
    nonce: &str,
    mut check: impl FnMut() -> Result<()>,
) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Acknowledgement {
        id: Id,
    }
    let start = Instant::now();
    let path = dir.join(name);
    loop {
        ensure!(start.elapsed() < LIMIT, "timed out waiting for {name}");
        check()?;
        if path.try_exists()? {
            let ack: Acknowledgement = serde_json::from_slice(&files::read_private(&path)?)?;
            ensure!(ack.id == nonce, "wrong lease in {name}");
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
}

fn basename(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .context("missing fixture basename")
}

fn poll(case: &Worker<'_>, inbox: &Path) -> Result<Value> {
    case.rt.pressure(health());
    case.rt.poll_inboxes()?;
    let status = case.rt.farm_request(Request::Status)?;
    let session = &status["grants"][0]["inbox"];
    ensure!(
        status["grants"].as_array().is_some_and(|g| g.len() == 1)
            && session["folder"] == basename(inbox)?
            && session["rejected"] == 0
            && session["checked_at"].as_u64().is_some_and(|t| t > 0)
            && case.rt.state.lock().jobs.is_empty(),
        "unexpected supervised session, rejection or worker activity"
    );
    Ok(status)
}

fn stopped(case: &Worker<'_>, status: &Value) -> Result<()> {
    let persisted = Queue::load(&case.rt.db)?;
    ensure!(
        status["active"] == json!([])
            && status["holds"][0]["mode"] == "reward"
            && status["holds"][0]["expected"].is_string()
            && persisted
                .conditions
                .holds
                .get(&target(&case.view.project, case.objective))
                .is_some_and(|hold| hold.mode == Mode::Reward)
            && !case.rt.state.lock().farm.accepts(case.view, &case.job)
            && !persisted.accepts(case.view, &case.job),
        "the stop must preserve the reward condition without an active permit"
    );
    Ok(())
}

fn retired(case: &Worker<'_>, inbox: &Path) -> Result<()> {
    case.rt.poll_inboxes()?;
    let status = case.rt.farm_request(Request::Status)?;
    stopped(case, &status)?;
    ensure!(
        status["grants"] == json!([]) && !inbox.join("health.json").try_exists()?,
        "the retired grant still has authority"
    );
    Ok(())
}

fn session(
    case: &Worker<'_>,
    dir: &Path,
    inbox: &Path,
    inspect: &Value,
    ids: &mut Vec<Id>,
) -> Result<Id> {
    let (round, expected) = match ids.len() {
        0 => (1, 3),
        3 => (2, 1),
        _ => bail!("unexpected rotation phase"),
    };
    ensure!(
        inbox.parent() == Some(case.rt.home.as_path()),
        "unexpected inbox parent"
    );
    let initial = poll(case, inbox)?;
    ensure!(
        initial["active"] == json!([])
            && initial["grants"][0]["inbox"]["accepted"] == 0
            && initial["grants"][0]["inbox"]["stopped"] == 0,
        "inbox was already used"
    );
    files::require_health(&inbox.join("health.json"))?;
    export(
        dir,
        &format!("inbox-{round}.json"),
        &json!({
            "home":basename(case.root)?, "folder":basename(inbox)?
        }),
    )?;
    let mut accepted = 0;
    let mut prior: Option<Permit> = None;
    let key = target(&case.view.project, case.objective);
    let start = Instant::now();
    loop {
        ensure!(
            start.elapsed() < LIMIT,
            "timed out in supervised session {round}"
        );
        std::thread::sleep(POLL);
        let status = poll(case, inbox)?;
        let report = &status["grants"][0]["inbox"];
        let count = report["accepted"]
            .as_u64()
            .context("missing acceptance count")?;
        let stops = report["stopped"].as_u64().context("missing stop count")?;
        ensure!(
            count <= expected && (count == accepted || count == accepted + 1),
            "unexpected number of accepted scheduler permits"
        );
        if status["active"] == json!([]) {
            if prior.is_none() && count == 0 && stops == 0 {
                continue;
            }
            let last = prior.context("stop before first permit")?;
            ensure!(
                count == accepted && accepted == expected && stops > 0 && now() < last.expires_at,
                "expected an explicit stop after all live permits"
            );
            stopped(case, &status)?;
            return Ok(last.nonce);
        }
        let (permit, admitted_at) = {
            let state = case.rt.state.lock();
            let queue = &state.farm;
            let p = queue
                .lease(&key, now())
                .context("missing live assignment")?;
            ensure!(
                queue.active.len() == 1
                    && p.scope == inspect["scope"]
                    && status["active"][0]["id"] == p.nonce
                    && p.project == case.view.project
                    && case.job.agent.as_ref() == Some(&p.agent)
                    && p.objective == case.objective
                    && p.kind == Kind::Implement
                    && p.mode == Mode::Reward
                    && queue.conditions.used.get(&p.nonce) == Some(&p.expires_at)
                    && queue.accepts(case.view, &case.job)
                    && !queue.excludes_issuance(case.view, &case.job),
                "permit does not match the live reward assignment"
            );
            case.rt.check_farm_job(&state, case.view, &case.job)?;
            (p.clone(), queue.conditions.clock)
        };
        if count == accepted {
            ensure!(
                prior.as_ref().is_some_and(|p| digest(p) == digest(&permit)),
                "permit changed without acceptance"
            );
            continue;
        }
        if let Some(previous) = &prior {
            ensure!(
                previous.issued_at < permit.issued_at
                    && admitted_at < previous.expires_at
                    && permit.expires_at > previous.expires_at
                    && previous.scope == permit.scope,
                "renewal did not overlap the earlier live permit"
            );
        }
        ensure!(!ids.contains(&permit.nonce), "reused permit nonce");
        ids.push(permit.nonce.clone());
        export(
            dir,
            &format!("accepted-{}.json", ids.len()),
            &json!({"id":permit.nonce}),
        )?;
        prior = Some(permit);
        accepted = count;
    }
}

pub(super) fn exercise(
    case: &Example,
    dir: &Path,
    first: &Path,
    signer: &str,
    inspect: Value,
) -> Result<()> {
    ensure!(case.rt.home == case._dir.path(), "wrong private test home");
    let worker = Worker {
        rt: &case.rt,
        root: case._dir.path(),
        view: &case.view,
        objective: "goal",
        job: case.job(),
    };
    exchange(
        &worker,
        dir,
        first,
        inspect,
        || {
            case.rt.farm_request(Request::Revoke {
                project: case.project.clone(),
            })?;
            ensure!(case.inspect().is_err(), "retired inspection still active");
            Ok(())
        },
        || {
            let second = supervised::start_public(case, signer)?;
            let request = case.inspection(true);
            let binding: FarmBinding =
                serde_json::from_value(case.rt.farm_request(case.inspection(true))?)?;
            let (fresh, bytes) = binding.checked_parts(&case.rt.db.identity().id(), &request)?;
            ensure!(
                fresh == case.inspect()?,
                "expected a matching signed inspection"
            );
            Ok((second, fresh, bytes))
        },
    )
}

pub(in crate::farm) fn exchange(
    case: &Worker<'_>,
    dir: &Path,
    first: &Path,
    mut inspect: Value,
    pause: impl Fn() -> Result<()>,
    resume: impl FnOnce() -> Result<(PathBuf, Value, Vec<u8>)>,
) -> Result<()> {
    ensure!(
        (case.rt.home == case.root || case.rt.home == case.root.join("worker"))
            && case.root.canonicalize()?.parent() == Some(dir.canonicalize()?.as_path()),
        "set TMPDIR to the private rotation fixture"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&case.rt.home, std::fs::Permissions::from_mode(0o700))?;
    }
    files::directory(&case.rt.home)?;
    ensure!(
        !dir.join("finish.json").try_exists()? && !dir.join("replace.json").try_exists()?,
        "stale rotation instructions"
    );
    let mut ids = Vec::with_capacity(4);
    let third = session(case, dir, first, &inspect, &mut ids)?;
    ensure!(
        !dir.join("replace.json").try_exists()?,
        "replacement requested before stop"
    );
    export(dir, "stopped-1.json", &json!({"id":third}))?;
    wait_for(dir, "replace.json", &third, || {
        let status = poll(case, first)?;
        ensure!(
            status["grants"][0]["inbox"]["accepted"] == 3,
            "unexpected additional permit"
        );
        stopped(case, &status)
    })?;
    pause()?;
    retired(case, first)?;
    let (second, fresh, bytes) = resume()?;
    ensure!(
        first != second
            && case
                .rt
                .check_inbox(
                    &case.rt.state.lock(),
                    &case.view.project,
                    basename(first)?,
                    &Request::Health,
                    now()
                )
                .is_err(),
        "retired supervision must not return"
    );
    ensure!(
        fresh["scope"] != inspect["scope"],
        "expected a fresh signed scope"
    );
    inspect["scope"] = fresh["scope"].clone();
    ensure!(inspect == fresh, "replacement changed the assignment");
    kithrail_store::save_private(&dir.join("replacement-binding.json"), bytes.as_slice())?;
    export(dir, "replacement-inspect.json", &fresh)?;
    let fourth = session(case, dir, &second, &fresh, &mut ids)?;
    pause()?;
    retired(case, &second)?;
    ensure!(
        !dir.join("finish.json").try_exists()?,
        "finish requested before final stop"
    );
    export(dir, "stopped-2.json", &json!({"id":fourth}))?;
    wait_for(dir, "finish.json", &fourth, || Ok(()))
}
