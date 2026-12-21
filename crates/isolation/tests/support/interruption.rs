//! Interrupt a real private guest with a check outstanding. Nothing from
//! the user's project, provider environment or installed profile is needed.
use super::*;
use anyhow::ensure;
use std::{path::Path, time::Duration};
use tokio::time::{Instant, timeout};

fn config(scratch: &Path) -> Result<Config> {
    diagnostic_config(Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: scratch.into(),
        diagnostics: false,
        limits: Limits::default(),
    })
}

async fn interrupt(scratch: &Path, abandon: bool) -> Result<()> {
    let token = CancellationToken::new();
    let mut vm = Session::boot(&config(scratch)?, token.clone()).await?;
    vm.seed("input/marker", b"private", false).await?;
    assert_eq!(vm.read("input/marker", 7).await?, b"private");
    if !abandon {
        ensure!(recover(scratch)? == 0, "reclaimed a live workspace");
    }
    let mut project = ProjectSpec::observe("Device", "Check interruption");
    let check = Check {
        name: "wait".into(),
        repo: "input".into(),
        argv: vec![
            "/bin/sh".into(),
            "-ec".into(),
            "test -f marker && sleep 45".into(),
        ],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    };
    project.checks.push(check.clone());
    let mut running = Box::pin(vm.check(&project, &check));
    ensure!(
        timeout(Duration::from_millis(350), &mut running)
            .await
            .is_err(),
        "guest check exited before interruption"
    );
    if abandon {
        // Only the private subprocess takes this path. Bypass all Rust
        // destructors while the guest and its broker channel are live.
        std::process::exit(77);
    }
    let at = Instant::now();
    token.cancel();
    let error = timeout(Duration::from_secs(2), running).await?.unwrap_err();
    ensure!(
        error.to_string().contains("interrupted by node policy"),
        "wrong interruption"
    );
    ensure!(
        vm.require_live().is_err(),
        "a cancelled guest could still admit a call"
    );
    // A retained session handle must not keep running a cancelled command.
    let ended = timeout(Duration::from_secs(2), vm.terminated()).await?;
    ensure!(
        ended.to_string().contains("guest exited"),
        "helper did not stop"
    );
    drop(vm);
    ensure!(
        scratch.read_dir()?.next().is_none(),
        "private workspace survived cancellation"
    );
    println!(
        "Guest helper stopped and scratch released in {:?}",
        at.elapsed()
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires the approved helper and a bootable private guest"]
async fn cancel_running_check() -> Result<()> {
    let root = tempfile::tempdir()?;
    interrupt(root.path(), false).await
}

#[tokio::test]
#[ignore = "disposable control process and a real private guest"]
async fn lost_controller() -> Result<()> {
    const CHILD: &str = "KITHRAIL_DISPOSABLE_BROKER";
    if std::env::var_os(CHILD).is_some() {
        return interrupt(&std::env::current_dir()?, true).await;
    }
    let root = tempfile::tempdir()?;
    let cfg = config(root.path())?;
    let mut child = tokio::process::Command::new(std::env::current_exe()?)
        .env_clear()
        .current_dir(root.path())
        .args([
            "--ignored",
            "--exact",
            "interruption::lost_controller",
            "--nocapture",
        ])
        .env("KITHRAIL_IMAGE", cfg.image)
        .env("KITHRAIL_VM", cfg.helper)
        .env(CHILD, "1")
        .kill_on_drop(true)
        .spawn()?;
    let result = timeout(Duration::from_secs(90), child.wait()).await??;
    ensure!(
        result.code() == Some(77),
        "controller did not reach the active check"
    );
    let at = Instant::now();
    ensure!(recover(root.path())? == 1, "abandoned volume missing");
    ensure!(
        recover(root.path())? == 0 && root.path().read_dir()?.next().is_none(),
        "second recovery was not empty"
    );
    println!("One abandoned volume reclaimed in {:?}", at.elapsed());
    Ok(())
}
