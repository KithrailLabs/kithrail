//! Verify a standalone Linux Rust test artifact in a disposable guest. The
//! selected binary is never executed on the host or given host environment
//! variables. This is opt-in and independent of other product workspaces.
use anyhow::{Context, Result, ensure};
use kithrail_core::{Check, ProjectSpec};
use kithrail_isolation::{Config, Limits, Session};
use kithrail_protocol::Reply;
use std::{env, fs, io::Read};
use tokio_util::sync::CancellationToken;

fn guest_limits(disk: Option<&std::ffi::OsStr>) -> Result<Limits> {
    let mut limits = Limits::default();
    if let Some(value) = disk {
        let mib = value
            .to_str()
            .context("expected a disk size in MiB")?
            .parse::<u32>()?;
        ensure!(
            (512..=4096).contains(&mib),
            "test disk must be between 512 and 4096 MiB"
        );
        limits.disk_mib = mib;
    }
    Ok(limits)
}

#[test]
fn larger_runtime_test_disk_preserves_the_host_safety_floor() -> Result<()> {
    assert_eq!(guest_limits(None)?.disk_mib, Limits::default().disk_mib);
    for value in ["511", "4097", "overflow", ""] {
        assert!(guest_limits(Some(value.as_ref())).is_err());
    }
    let limits = guest_limits(Some("3072".as_ref()))?;
    assert_eq!(limits.disk_mib, 3072);
    assert_eq!(limits.min_free_mib, Limits::default().min_free_mib);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a provisioned private guest and an explicitly selected Linux libtest binary"]
async fn standalone_linux_tests() -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = Config {
        image: env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: env::var_os("KITHRAIL_VM").context("KITHRAIL_VM")?.into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: guest_limits(env::var_os("KITHRAIL_TEST_DISK_MIB").as_deref())?,
    };
    let test = env::var_os("KITHRAIL_TEST_BINARY").context("KITHRAIL_TEST_BINARY")?;
    let max = 96 * 1024 * 1024;
    ensure!(
        fs::symlink_metadata(&test)?.is_file(),
        "expected a regular test artifact"
    );
    let mut bytes = Vec::new();
    fs::File::open(test)?
        .take(max + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= max && bytes.starts_with(b"\x7fELF"),
        "expected a Linux ELF test binary up to 96 MiB"
    );
    let mut argv = vec![
        "./trial".to_string(),
        "--test-threads=1".into(),
        "--nocapture".into(),
    ];
    let selected = env::var_os("KITHRAIL_TEST_NAME");
    let exact = selected.is_some();
    if let Some(name) = selected {
        let name = name
            .into_string()
            .map_err(|_| anyhow::anyhow!("expected a UTF-8 test name"))?;
        ensure!(
            (1..=240).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_:".contains(&b)),
            "choose a single test name"
        );
        argv.extend(["--include-ignored".into(), "--exact".into(), name]);
    }
    let check = Check {
        name: "isolated-tests".into(),
        repo: "source".into(),
        argv,
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    };
    let mut spec = ProjectSpec::observe("Linux guest", "Verify the selected test binary");
    spec.checks.push(check.clone());
    let mut session = Session::boot(&config, CancellationToken::new()).await?;
    eprintln!("Guest artifact BLAKE3 {}", blake3::hash(&bytes));
    let result = async {
        session.seed("source/trial", &bytes, true).await?;
        session.check(&spec, &check).await
    }
    .await;
    session.finish().await?;
    ensure!(
        root.path().read_dir()?.next().is_none(),
        "guest scratch directory still occupied"
    );
    let Reply::Check {
        code,
        stdout,
        stderr,
        truncated,
    } = result?
    else {
        anyhow::bail!("unexpected test response")
    };
    // Quote untrusted output. Do not emit guest terminal control sequences.
    eprintln!("guest status {code} stdout {stdout:?} stderr {stderr:?}");
    ensure!(
        code == 0 && !truncated && valid_summary(&stdout, exact),
        "guest validation failed, was truncated or selected the wrong number of tests"
    );
    Ok(())
}

fn valid_summary(output: &str, exact: bool) -> bool {
    output
        .lines()
        .rfind(|line| !line.trim().is_empty())
        .and_then(|line| line.strip_prefix("test result: ok. "))
        .and_then(|tail| tail.split_once(" passed; 0 failed; "))
        .and_then(|(count, _)| count.parse::<u64>().ok())
        .is_some_and(|count| count > 0 && (!exact || count == 1))
}

#[test]
fn guest_report_requires_a_complete_nonempty_result() {
    let many = "running 2 tests\ntest result: ok. 2 passed; 0 failed; 1 ignored\n\n";
    assert!(valid_summary(many, false));
    assert!(!valid_summary(many, true));
    assert!(!valid_summary(
        "test result: ok. 0 passed; 0 failed; 2 ignored",
        false
    ));
    assert!(!valid_summary(
        &format!("{many}test result: FAILED. 1 passed; 1 failed; 0 ignored"),
        false
    ));
    assert!(!valid_summary(
        "test result: ok. 1 passed; 1 failed; 0 ignored",
        true
    ));
    assert!(valid_summary(
        "test result: ok. 1 passed; 0 failed; 2 ignored",
        true
    ));
}
