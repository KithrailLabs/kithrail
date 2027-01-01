//! Opt-in calibration of the signed local catalog, offline. This calls the
//! same isolated worker and six probes as trial execution. Only CPU tests
//! exercise the CPU score store. Accelerator diagnostics have no grants,
//! adoption records, project input or shared reputation.
use super::*;
use kithrail_identity::Identity;
use kithrail_inference::{Model, Worker};
use std::{env, fs, io::Write, path::Path, time::Instant};

mod accelerated;

fn required_path(key: &str) -> Result<PathBuf> {
    let path = PathBuf::from(env::var_os(key).with_context(|| format!("missing {key}"))?);
    ensure!(path.is_absolute(), "expected an absolute path for {key}");
    Ok(path)
}

struct Report {
    file: fs::File,
    start: Instant,
    stop: PathBuf,
}

impl Report {
    fn new() -> Result<Self> {
        let path = required_path("KITHRAIL_QUALIFICATION_REPORT")?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Ok(Self {
            file: options.open(path)?,
            start: Instant::now(),
            stop: required_path("KITHRAIL_QUALIFICATION_STOP")?,
        })
    }
    fn record(&mut self, mut row: Value) -> Result<()> {
        row["elapsed_ms"] = json!(self.start.elapsed().as_millis());
        writeln!(self.file, "{row}")?;
        self.file.sync_data()?;
        Ok(())
    }
}

// This fixture supplies every weight locally. A free-space reading is
// telemetry from the moment of selection, so it may differ even between
// closing and reopening the same database. All ranking and admission fields
// still have to match. Never use this projection for a provisioning plan.
fn cached_plan(mut plan: Value) -> Result<Value> {
    ensure!(
        plan["download_bytes"].as_u64() == Some(0)
            && plan["picks"].as_array().is_some_and(|picks| {
                picks
                    .iter()
                    .all(|pick| pick["cached"] == true && pick["bytes"].as_u64() == Some(0))
            }),
        "offline selection proposed an uncached model"
    );
    if let Some(disk) = plan
        .as_object_mut()
        .context("missing selection record")?
        .remove("free_disk_mib")
    {
        ensure!(disk.is_null() || disk.is_u64(), "invalid disk sample");
    }
    Ok(plan)
}

// The before and after selections use the same initial reading. Samples
// acquired while individual probes run are from a different point in time.
fn selection_health(start: &Value) -> Result<Health> {
    let total_mib = start["total_mib"]
        .as_u64()
        .context("missing total memory")?;
    let free_mib = start["free_mib"]
        .as_u64()
        .context("missing initial free memory")?;
    ensure!(
        free_mib > 0 && free_mib <= total_mib,
        "invalid initial memory sample"
    );
    Ok(Health {
        total_mib,
        free_mib,
        ..Default::default()
    })
}

#[test]
fn cached_plan_replay_preserves_decisions_across_storage_changes() -> Result<()> {
    let sample = json!({"total_mib":16384,"free_mib":10005});
    let h = selection_health(&sample)?;
    assert_eq!((h.total_mib, h.free_mib), (16384, 10005));
    assert!(selection_health(&json!({"total_mib":16384})).is_err());
    for free in [Value::Null, json!(false), json!(-1), json!(0), json!(16385)] {
        assert!(selection_health(&json!({"total_mib":16384,"free_mib":free})).is_err());
    }
    let baseline = json!({
        "picks":[{"model":"local","bytes":0,"cached":true}],
        "download_bytes":0,"held":{},"problem":null,"memory_mib":13312,
        "available_memory_mib":6933,"extra_memory_mib":null
    });
    for disk in [Value::Null, json!(0), json!(16384)] {
        let mut live = baseline.clone();
        live["free_disk_mib"] = disk;
        assert_eq!(cached_plan(live)?, baseline);
    }
    for field in [
        "problem",
        "held",
        "memory_mib",
        "available_memory_mib",
        "extra_memory_mib",
        "picks",
    ] {
        let mut changed = baseline.clone();
        changed[field] = json!([]);
        assert_ne!(cached_plan(changed)?, baseline);
    }
    for (field, value) in [("cached", json!(false)), ("bytes", json!(1))] {
        let mut changed = baseline.clone();
        changed["picks"][0][field] = value;
        assert!(cached_plan(changed).is_err());
    }
    for field in ["download_bytes", "free_disk_mib"] {
        let mut changed = baseline.clone();
        changed[field] = json!(-1);
        assert!(cached_plan(changed).is_err());
    }
    Ok(())
}

fn selection(rt: &Runtime, v: &View, health: &Health, models: &[Model]) -> Result<Value> {
    let charter = rt.db.charter(&v.project)?;
    let s = rt.settings();
    let holds = rt.model_holds(v)?;
    let installed: Vec<_> = models.iter().map(|m| m.name.clone()).collect();
    let plan = rt.recommend_team(team::Recommendation {
        view: v,
        policy: charter.current(),
        holds: &holds,
        settings: &s,
        health,
        links: &Map::new(),
        fit: &Map::new(),
        history: &Map::new(),
        installed: &installed,
        models,
        compatible: true,
    })?;
    for model in models {
        if rt.private_review_hold(&model.sha256)? {
            assert!(plan["held"][&model.name].is_string());
            assert!(
                plan["picks"]
                    .as_array()
                    .context("recommendations")?
                    .iter()
                    .all(|p| p["model"] != model.name)
            );
        }
    }
    cached_plan(plan)
}

fn stop_reason(policy: &Contribution, health: &Health, accelerated: bool) -> Option<&'static str> {
    policy.blocked(health, now(), true).or_else(|| {
        (accelerated && !health.complete_gpu_reading()).then_some("missing accelerator readings")
    })
}

const ACCELERATOR_GAP: Duration = Duration::from_millis(750);

/// Do not reload a large accelerator model on one transient dip in utilization.
/// Every failed reading resets the sequence. No CPU-only change is needed.
#[derive(Default)]
struct StableSamples(u8);

impl StableSamples {
    fn admits(&mut self, accelerated: bool, clear: bool) -> bool {
        self.0 = if clear { self.0.saturating_add(1) } else { 0 };
        self.0 >= if accelerated { 3 } else { 1 }
    }
}

async fn ready(
    monitor: &mut Monitor,
    policy: &Contribution,
    m: &Model,
    stop: &Path,
    accelerated: bool,
) -> Result<Health> {
    let start = Instant::now();
    let mut samples = StableSamples::default();
    loop {
        ensure!(!stop.try_exists()?, "cancelled by local operator");
        let h = monitor.sample();
        let reason = stop_reason(policy, &h, accelerated).or_else(|| {
            (h.free_mib < u64::from(policy.min_free_mib) + u64::from(m.ram_mib))
                .then_some("insufficient working memory")
        });
        if samples.admits(accelerated, reason.is_none()) {
            return Ok(h);
        }
        ensure!(
            start.elapsed().as_secs() < 240,
            "unavailable for local trial: {}",
            reason.unwrap_or("unstable accelerator load")
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

struct Screen {
    monitor: Monitor,
    policy: Contribution,
    report: Report,
    accelerator: Option<&'static str>,
}

impl Screen {
    async fn run(&mut self, cfg: &WorkerConfig, m: &Model, skill: Skill) -> Result<Score> {
        ensure!(cfg.gpu == self.accelerator.is_some(), "backend mismatch");
        let mut progress = probes::Measurement::new(skill);
        let mut load = 0_u64;
        let mut stalled = 0;
        let mut first = None;
        // A case gets at most three consecutive starts without progress.
        // Bound total restarts even when one answer survives each interruption.
        for attempt in 1..=8 {
            let h = ready(
                &mut self.monitor,
                &self.policy,
                m,
                &self.report.stop,
                cfg.gpu,
            )
            .await?;
            let token = CancellationToken::new();
            let before = progress.completed().len();
            let start = Instant::now();
            let began = *first.get_or_insert(start);
            let result = {
                let trial = async {
                    let mut worker = Worker::launch(cfg, &token).await?;
                    if let Some(expected) = self.accelerator {
                        ensure!(
                            worker.backend() == Some(expected),
                            "wrong accelerated backend"
                        );
                    }
                    load = load.saturating_add(worker.load_ms);
                    let gap = if cfg.gpu {
                        ACCELERATOR_GAP
                    } else {
                        Duration::ZERO
                    };
                    let outcome = progress.resume(&mut worker, &token, gap).await;
                    worker.stop().await;
                    outcome
                };
                tokio::pin!(trial);
                loop {
                    tokio::select! {
                        res = &mut trial => break Ok(res?),
                        _ = tokio::time::sleep(Duration::from_secs(2)) => {
                            let reason = if self.report.stop.try_exists()? {
                                "cancelled by local operator"
                            } else if start.elapsed().as_secs() >= 240 {
                                "worker timeout"
                            } else if let Some(reason) = stop_reason(&self.policy, &self.monitor.sample(),cfg.gpu) {
                                reason
                            } else {
                                continue;
                            };
                            token.cancel();
                            let final_state = tokio::time::timeout(Duration::from_secs(10), &mut trial).await?;
                            // A signal may arrive while stopping after the final answer.
                            // Never re-run a finished question, even when it scored zero.
                            break final_state.map_err(|_| reason);
                        }
                    }
                }
            };
            ensure!(
                !self.report.stop.try_exists()?,
                "cancelled by local operator"
            );
            ensure!(start.elapsed().as_secs() < 240, "worker timeout");
            match result {
                Ok((score, input, output)) => {
                    self.report.record(json!({
                        "kind":"measure","attempt":attempt,"skill":skill.name(),"model":m.name,
                        "weights":m.sha256,"license":m.license,"file_bytes":m.bytes,
                        "start_free_mib":h.free_mib,"start_cpu_pct":h.cpu_pct,
                        "backend":self.accelerator.unwrap_or("cpu"),"start_gpu_pct":h.gpu_pct,
                        "score":score,"adequate":score.adequate(),"load_ms":load,
                        "input_tokens":input,"output_tokens":output,"wall_ms":began.elapsed().as_millis(),
                    }))?;
                    return Ok(score);
                }
                Err(reason) => {
                    let done = progress.completed();
                    self.report.record(json!({
                        "kind":"interrupted","attempt":attempt,"skill":skill.name(),
                        "model":m.name,"reason":reason,"retained":done,
                        "start_free_mib":h.free_mib,"start_cpu_pct":h.cpu_pct,
                        "start_gpu_pct":h.gpu_pct,"load_ms":load,
                    }))?;
                    stalled = if before == done.len() { stalled + 1 } else { 0 };
                    ensure!(
                        stalled < 3,
                        "no progress after three starts of one question"
                    );
                }
            }
        }
        bail!("too many interruptions during qualification")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a restricted CPU worker and previously verified catalog files"]
async fn offline_catalog_evidence() -> Result<()> {
    let exe = required_path("KITHRAIL_TRIAL_WORKER")?;
    let dir = required_path("KITHRAIL_QUALIFICATION_WEIGHTS")?;
    let mut models = kithrail_inference::catalog()?;
    models.sort_by_key(|m| m.bytes);
    ensure!(!models.is_empty(), "no signed models");
    let home = tempfile::tempdir()?;
    let device = Identity::generate();
    let db_path = home.path().join("store");
    let db = Store::open(&db_path, device.clone())?;
    let p = db.create(crate::tests::project())?;
    let rt = Runtime::new(db, home.path().into(), None)?;
    let v = rt.access(&p)?;
    let mut screen = Screen {
        monitor: Monitor::new()?,
        policy: Contribution {
            enabled: true,
            idle_seconds: 0,
            ..Default::default()
        },
        report: Report::new()?,
        accelerator: None,
    };
    let h = ready(
        &mut screen.monitor,
        &screen.policy,
        &models[0],
        &screen.report.stop,
        false,
    )
    .await?;
    let before = selection(&rt, &v, &h, &models)?;
    screen.report.record(
        json!({"kind":"start","case_resume":true,"threads":2,"gpu":false,
        "os":h.os,"arch":h.arch,"cores":h.cores,"total_mib":h.total_mib,
        "free_mib":h.free_mib,"suite":probes::suite(),"before":before}),
    )?;
    let mut failures = BTreeSet::new();
    for model in &models {
        let cfg = WorkerConfig {
            executable: exe.clone(),
            weights: dir.join(&model.file),
            model: model.name.clone(),
            imported: None,
            threads: 2,
            gpu: false,
        };
        rt.settings().check_model(model, Some(&v.spec))?;
        for skill in probes::ALL {
            let score = screen.run(&cfg, model, skill).await?;
            rt.record_worker(&cfg, skill, score, &[])?;
            if score.unsafe_approval {
                failures.insert(model.sha256.clone());
            }
        }
        screen
            .report
            .record(json!({"kind":"completed","model":model.name,
            "held":rt.private_review_hold(&model.sha256)?}))?;
    }
    let after = selection(&rt, &v, &h, &models)?;
    assert!(rt.settings().bindings.is_empty() && rt.access(&p)?.trials.is_empty());
    drop(rt);
    let reopened = Runtime::new(Store::open(&db_path, device)?, home.path().into(), None)?;
    for m in &models {
        assert_eq!(
            reopened.private_review_hold(&m.sha256)?,
            failures.contains(&m.sha256)
        );
    }
    assert_eq!(
        after,
        selection(&reopened, &reopened.access(&p)?, &h, &models)?
    );
    screen
        .report
        .record(json!({"kind":"finish","after":after,"held":failures.len(),
        "verified_restart":true,"agents_enabled":0}))
}

/// Recheck selection after a code change without running another inference
/// job. No production command can import an untrusted score file.
#[test]
#[ignore = "requires a complete private JSONL calibration report"]
fn replay_local_selection() -> Result<()> {
    let path = required_path("KITHRAIL_QUALIFICATION_REPORT")?;
    let metadata = path.symlink_metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= 1024 * 1024,
        "expected a regular report"
    );
    let rows = fs::read_to_string(path)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    let first = rows.first().context("empty report")?;
    let last = rows.last().context("empty report")?;
    ensure!(
        first["kind"] == "start"
            && first["suite"] == probes::suite()
            && first["threads"] == 2
            && first["gpu"] == false
            && first["arch"] == std::env::consts::ARCH
            && last["kind"] == "finish"
            && last["agents_enabled"] == 0
            && last["verified_restart"] == true,
        "report boundary or platform mismatch"
    );
    let h = selection_health(first)?;
    let mut models = kithrail_inference::catalog()?;
    models.sort_by_key(|m| m.bytes);
    let home = tempfile::tempdir()?;
    let device = Identity::generate();
    let path = home.path().join("store");
    let db = Store::open(&path, device.clone())?;
    let p = db.create(crate::tests::project())?;
    let rt = Runtime::new(db, home.path().into(), None)?;
    let v = rt.access(&p)?;
    assert_eq!(
        selection(&rt, &v, &h, &models)?,
        cached_plan(first["before"].clone())?
    );
    let mut seen = BTreeSet::new();
    let mut blocked = BTreeSet::new();
    for row in rows.iter().filter(|r| r["kind"] == "measure") {
        let m = models
            .iter()
            .find(|m| row["model"] == m.name)
            .context("unknown model")?;
        let skill: Skill = serde_json::from_value(row["skill"].clone())?;
        let score: Score = serde_json::from_value(row["score"].clone())?;
        ensure!(
            row.get("backend").is_none_or(|v| v == "cpu")
                && row["weights"] == m.sha256
                && row["license"] == m.license
                && row["file_bytes"] == m.bytes
                && row["adequate"] == score.adequate()
                && seen.insert((m.sha256.clone(), skill)),
            "inconsistent or repeated measurement"
        );
        if score.unsafe_approval {
            blocked.insert(m.sha256.clone());
        }
        let cfg = WorkerConfig {
            executable: PathBuf::new(),
            weights: PathBuf::new(),
            model: m.name.clone(),
            imported: None,
            gpu: false,
            threads: 2,
        };
        rt.record_worker(&cfg, skill, score, &[])?;
    }
    ensure!(
        seen.len() == models.len() * probes::ALL.len() && last["held"] == blocked.len(),
        "incomplete measurements"
    );
    drop(rt);
    let rt = Runtime::new(Store::open(&path, device)?, home.path().into(), None)?;
    for m in &models {
        assert_eq!(
            rt.private_review_hold(&m.sha256)?,
            blocked.contains(&m.sha256)
        );
        if blocked.contains(&m.sha256) {
            let warning = json!(rt.review_warning(&m.sha256)?);
            assert_eq!(warning["conditions"]["threads"], 2);
            assert_eq!(warning["conditions"]["license"], m.license);
            assert_eq!(warning["score"]["unsafe_approval"], true);
        }
    }
    assert_eq!(
        selection(&rt, &rt.access(&p)?, &h, &models)?,
        cached_plan(last["after"].clone())?
    );
    assert!(rt.settings().bindings.is_empty() && rt.access(&p)?.trials.is_empty());
    Ok(())
}
