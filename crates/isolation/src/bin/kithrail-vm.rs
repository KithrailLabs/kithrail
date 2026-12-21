//! Separate, narrowly entitled VM process. It never receives provider credentials.
#[cfg(target_os = "macos")]
#[path = "../apple.rs"]
mod backend;
#[cfg(target_os = "linux")]
#[path = "../firecracker.rs"]
mod backend;

#[cfg(unix)]
use anyhow::{Context, Result};
#[cfg(unix)]
use kithrail_protocol::{MAX_FRAME, frame, read_frame};
#[cfg(unix)]
use std::io::{Read, Write};

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    anyhow::bail!(
        "Windows cannot host isolated Kithrail guests. Use a Linux or Apple Silicon execution peer."
    )
}

#[cfg(unix)]
fn main() -> Result<()> {
    #[cfg(target_os = "linux")]
    backend::prepare_control()?;
    // The Linux root service has a separate connection monitor and must
    // run the jailer's cleanup path when the unprivileged relay disappears.
    #[cfg(target_os = "linux")]
    let service = unsafe { libc::geteuid() } == 0;
    #[cfg(not(target_os = "linux"))]
    let service = false;
    if !service {
        anyhow::ensure!(
            kithrail_supervision::watch_controller()?,
            "expected daemon output pipe"
        );
    }
    let request = read_frame(&mut std::io::stdin(), 16384)?;
    let boot: kithrail_isolation::Boot = serde_json::from_slice(&request)?;
    boot.check()?;
    backend::run(boot)
}

#[cfg(unix)]
fn bridge(mut stream: impl Read + Write) -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let payload = match read_frame(&mut input, MAX_FRAME) {
            Ok(bytes) => bytes,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|v| v.kind() == std::io::ErrorKind::UnexpectedEof) =>
            {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        stream.write_all(&frame(&payload, MAX_FRAME)?)?;
        stream.flush()?;
        let reply = read_frame(&mut stream, MAX_FRAME).context("virtual socket closed")?;
        output.write_all(&frame(&reply, MAX_FRAME)?)?;
        output.flush()?;
    }
}
