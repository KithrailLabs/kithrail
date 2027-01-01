//! Accelerator-only comparison of the same prompts and scoring rules.
//! These measurements never update CPU observations, a project or a grant.
use super::*;

fn identity(path: &Path) -> Result<String> {
    ensure!(
        path.is_file() && !path.is_symlink(),
        "expected a regular local worker"
    );
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(fs::File::open(path)?)?;
    Ok(hasher.finalize().to_hex().to_string())
}

#[test]
fn accelerator_requires_consecutive_available_samples() {
    let mut readings = StableSamples::default();
    for (clear, permitted) in [
        (true, false),
        (true, false),
        (false, false),
        (true, false),
        (true, false),
        (true, true),
        (true, true),
        (false, false),
        (true, false),
    ] {
        assert_eq!(readings.admits(true, clear), permitted);
    }
    let mut cpu = StableSamples::default();
    assert!(!cpu.admits(false, false));
    assert!(cpu.admits(false, true));
}

#[test]
fn missing_telemetry_interrupts_an_accelerated_comparison() {
    let policy = Contribution {
        enabled: true,
        idle_seconds: 0,
        ..Default::default()
    };
    let mut h = Health {
        idle_secs: Some(800),
        on_ac: Some(true),
        total_mib: 8192,
        free_mib: 6000,
        ..Default::default()
    };
    assert!(stop_reason(&policy, &h, false).is_none());
    assert!(stop_reason(&policy, &h, true).is_some());
    h.gpu_pct = Some(20);
    assert!(stop_reason(&policy, &h, true).is_none());
    h.gpu_incomplete = true;
    assert!(stop_reason(&policy, &h, true).is_some());
    h.gpu_incomplete = false;
    h.gpu_pct = Some(policy.max_gpu_percent);
    assert!(stop_reason(&policy, &h, true).is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated accelerated worker, approved test hardware and local signed catalog weights"]
async fn compare_catalog() -> Result<()> {
    let backend = match env::var("KITHRAIL_QUALIFICATION_ACCELERATOR").as_deref() {
        Ok("metal") if cfg!(target_os = "macos") => "metal",
        Ok("cuda") if cfg!(target_os = "linux") => "cuda",
        _ => bail!("select a supported accelerator explicitly"),
    };
    let exe = required_path("KITHRAIL_TRIAL_WORKER")?;
    let digest = identity(&exe)?;
    let dir = required_path("KITHRAIL_QUALIFICATION_WEIGHTS")?;
    let mut models = kithrail_inference::catalog()?;
    models.sort_by_key(|m| m.bytes);
    ensure!(!models.is_empty(), "no signed models");
    let policy = Settings::default();
    let mut screen = Screen {
        monitor: Monitor::new()?,
        policy: Contribution {
            enabled: true,
            idle_seconds: 0,
            ..Default::default()
        },
        report: Report::new()?,
        accelerator: Some(backend),
    };
    let h = ready(
        &mut screen.monitor,
        &screen.policy,
        &models[0],
        &screen.report.stop,
        true,
    )
    .await?;
    screen.report.record(json!({
        "kind":"accelerator_start", "case_resume":true, "threads":2, "gpu":true, "backend":backend,
        "worker_blake3":digest, "suite":probes::suite(), "os":h.os,
        "arch":h.arch, "cores":h.cores, "total_mib":h.total_mib,
        "inter_prompt_ms":ACCELERATOR_GAP.as_millis(), "clear_samples":3,
        "gpu_limit":screen.policy.max_gpu_percent, "cpu_limit":screen.policy.max_cpu_percent,
        "min_free_mib":screen.policy.min_free_mib,
    }))?;
    let mut unsafe_reviews = 0;
    for model in &models {
        policy.check_model(model, None)?;
        let cfg = WorkerConfig {
            executable: exe.clone(),
            weights: dir.join(&model.file),
            model: model.name.clone(),
            imported: None,
            threads: 2,
            gpu: true,
        };
        let mut unsafe_approval = false;
        for skill in probes::ALL {
            let score = screen.run(&cfg, model, skill).await?;
            ensure!(
                score.cases.is_some() && score.consistent(skill),
                "inconsistent comparison"
            );
            unsafe_approval |= score.unsafe_approval;
        }
        unsafe_reviews += usize::from(unsafe_approval);
        screen.report.record(json!({
            "kind":"compared","model":model.name, "unsafe_approval":unsafe_approval,
        }))?;
    }
    ensure!(
        identity(&exe)? == digest,
        "worker changed during comparison"
    );
    screen.report.record(json!({
        "kind":"accelerator_finish", "unsafe_models":unsafe_reviews, "agents_enabled":0,
        "records_imported":0, "worker_blake3":digest,
    }))
}
