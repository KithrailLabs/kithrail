//! Guest-only acceptance check for a self-hosted regression-test proposal.
//! Compile and run the real Kithrail module unchanged. Then compile the same
//! test against three deliberate behavior changes in fresh VM-local files.
use std::{fs, io, process::Command};

const SOURCE: &str = "crates/providers/src/threads.rs";
const TEST: &str = "crates/providers/tests/thread_budget.rs";
const NAME: &str = "odd_thread_budget";

fn compile(path: &str) -> io::Result<()> {
    let status = Command::new("rustc")
        .args(std::env::args_os().skip(1))
        .args(["--edition=2024", "--test", path, "-o", "thread-tests"])
        .status()?;
    assert!(status.success(), "thread tests must compile");
    Ok(())
}

fn main() -> io::Result<()> {
    let source = fs::read_to_string(SOURCE)?;
    let test = fs::read_to_string(TEST)?;
    compile(TEST)?;
    // The module brings its own unit tests. Their count may change independently
    // of this proposal. Require the requested test to run and the full suite to pass.
    let original = Command::new("./thread-tests")
        .args(["--format", "pretty", "--color", "never", "--test-threads=1"])
        .output()?;
    let expected = format!("test {NAME} ... ok");
    let output = String::from_utf8_lossy(&original.stdout);
    assert!(
        original.status.success() && output.lines().any(|line| line == expected),
        "both the new and existing tests must pass against Kithrail\n{output}"
    );
    fs::create_dir_all("mutant/tests")?;
    fs::create_dir_all("mutant/src")?;
    fs::write("mutant/tests/thread_budget.rs", &test)?;
    let variants = [
        ("rounding down", ".div_ceil(2)", " / 2"),
        ("resuming too early", "from_secs(300)", "from_secs(299)"),
        ("resuming too late", "from_secs(300)", "from_secs(301)"),
    ];
    for (label, from, to) in variants {
        let mutant = source.replacen(from, to, 1);
        assert_ne!(source, mutant, "adjust the fixture for this revision");
        fs::write("mutant/src/threads.rs", mutant)?;
        compile("mutant/tests/thread_budget.rs")?;
        let run = Command::new("./thread-tests")
            .args(["--exact", NAME])
            .output()?;
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.code() == Some(101)
                && out.contains(&format!("test {NAME} ... FAILED"))
                && out.contains("assertion"),
            "missing regression coverage for {label}"
        );
        println!("Detected {label}");
    }
    Ok(())
}
