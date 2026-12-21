//! Fixed, explicitly requested diagnostics. No project or provider arguments.
//! Exercise the production VM path, including authenticated reads and teardown.
use super::*;

#[derive(Debug, Serialize)]
pub struct GuestTest {
    pub arch: &'static str,
    pub memory_mib: u32,
    pub disk_mib: u32,
    pub boot_millis: [u64; 2],
    pub elapsed_millis: u64,
}

/// Sizing is capped even when the user has configured a large build machine.
/// Never raise the configured limits or reduce the storage reserve.
pub fn diagnostic_config(mut vm: Config) -> Result<Config> {
    vm.limits.check()?;
    vm.limits.cores = 1;
    vm.limits.memory_mib = vm.limits.memory_mib.min(512);
    vm.limits.disk_mib = vm.limits.disk_mib.min(128);
    vm.limits.seconds = vm.limits.seconds.min(60);
    vm.limits.pids = vm.limits.pids.min(64);
    vm.limits.transfer_mib = vm.limits.transfer_mib.min(1);
    ensure!(
        vm.limits.transfer_mib > 0,
        "allow at least 1 MiB of guest transfers to run the test"
    );
    vm.diagnostics = false;
    Ok(vm)
}

// Run exactly the same recipe in two fresh guests. A stale filesystem fails
// before the second marker is written. Neither a shell nor an input filename
// can be selected by a local control request.
const PROBE: &str = r#"
[ "$(id -u)" = 1000 ] || exit 21
[ "$(ls -1 /sys/class/net)" = lo ] || exit 22
/bin/busybox ip addr show dev lo | grep -q '127.0.0.1/' || exit 23
[ -z "$(awk 'NR > 1 && $1 != "lo" {print $1}' /proc/net/route)" ] || exit 24
[ -z "$(cat /proc/cmdline)" ] && [ ! -w /bin ] || exit 25
[ ! -e last-run ] || exit 26
[ -s sample ] || exit 27
cat sample > last-run
printf '%s' "$(uname -m)"
"#;

fn problem(code: i32) -> &'static str {
    match code {
        21 => "unexpected guest user",
        22..=24 => "expected only the private loopback interface",
        25 => "unexpected guest system access",
        26 => "previous workspace contents are visible",
        27 => "missing test input",
        _ => "guest command failed",
    }
}

pub async fn test_guest(config: Config, token: CancellationToken) -> Result<GuestTest> {
    let vm = diagnostic_config(config)?;
    let start = Instant::now();
    let mut times = [0; 2];
    let check = Check {
        repo: "sample".into(),
        name: "guest-test".into(),
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec!["/bin/sh".into(), "-ec".into(), PROBE.into()],
    };
    let mut spec = ProjectSpec::observe("Private workspace", "Local installation check");
    spec.checks.push(check.clone());
    for (index, elapsed) in times.iter_mut().enumerate() {
        ensure!(!token.is_cancelled(), "guest test cancelled");
        let begin = Instant::now();
        let mut guest = Session::boot(&vm, token.clone())
            .await
            .with_context(|| format!("could not start test guest {} of 2", index + 1))?;
        *elapsed = begin.elapsed().as_millis() as u64;
        let scratch = guest._volume.path().to_owned();
        let input: [u8; 32] = rand::random();
        guest.seed("sample/sample", &input, false).await?;
        match guest.check(&spec, &check).await? {
            Reply::Check {
                code: 0, stdout, ..
            } => ensure!(
                stdout == std::env::consts::ARCH,
                "unexpected guest processor architecture"
            ),
            Reply::Check { code, .. } => bail!("guest test failed ({code}) · {}", problem(code)),
            _ => bail!("unexpected guest response"),
        }
        ensure!(
            guest.read("sample/last-run", 32).await? == input,
            "guest data did not round-trip"
        );
        guest
            .finish()
            .await
            .context("guest shutdown did not finish")?;
        ensure!(!scratch.try_exists()?, "guest workspace cleanup failed");
    }
    ensure!(!token.is_cancelled(), "guest test cancelled");
    Ok(GuestTest {
        arch: std::env::consts::ARCH,
        memory_mib: vm.limits.memory_mib,
        disk_mib: vm.limits.disk_mib,
        boot_millis: times,
        elapsed_millis: start.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_does_not_borrow_more_resources() {
        let mut vm = Config {
            image: PathBuf::new(),
            helper: PathBuf::new(),
            scratch: PathBuf::new(),
            diagnostics: true,
            limits: Limits::default(),
        };
        vm.limits.memory_mib = 256;
        vm.limits.seconds = 10;
        let mut cfg = diagnostic_config(vm).unwrap();
        assert_eq!(
            (
                cfg.limits.cores,
                cfg.limits.memory_mib,
                cfg.limits.seconds,
                cfg.limits.disk_mib
            ),
            (1, 256, 10, 128)
        );
        assert!(!cfg.diagnostics);
        cfg.limits.transfer_mib = 0;
        assert!(diagnostic_config(cfg).is_err());
    }
}
