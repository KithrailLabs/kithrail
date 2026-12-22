//! Trusted test node for verify_peer_lan.py. The guest only runs kithraild.
//! Peer traffic goes directly over a private virtual Ethernet switch. The
//! separate virtio console accepts control frames from the local test runner.
#[cfg(target_os = "linux")]
mod fixture {
    use anyhow::{Context, Result, bail, ensure};
    use kithrail_protocol::{MAX_FRAME, read_frame};
    use std::{
        fs::{File, OpenOptions, read_dir, read_to_string},
        io::Write,
        os::unix::net::UnixStream,
        path::Path,
        process::{Child, Command, Stdio},
        thread,
        time::Duration,
    };

    const CONTROL: &str = "/tmp/node/control.sock";

    struct Daemon(Child);

    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Daemon {
        fn start() -> Result<Self> {
            let mut daemon = Daemon(
                Command::new("/sbin/kithraild")
                    .current_dir("/tmp")
                    .env_clear()
                    .env("HOME", "/tmp")
                    .env("TMPDIR", "/tmp")
                    .env("KITHRAIL_HOME", "/tmp/node")
                    .env("KITHRAIL_KEY_FILE", "/tmp/device")
                    .arg("serve")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .spawn()?,
            );
            for _ in 0..600 {
                ensure!(daemon.0.try_wait()?.is_none(), "test daemon exited");
                if UnixStream::connect(CONTROL).is_ok() {
                    return Ok(daemon);
                }
                thread::sleep(Duration::from_millis(100));
            }
            bail!("test control endpoint timed out")
        }
    }

    fn reply(wire: &mut File, kind: u8, payload: &[u8]) -> Result<()> {
        ensure!(payload.len() < MAX_FRAME, "oversized reply");
        wire.write_all(&((payload.len() + 1) as u32).to_be_bytes())?;
        wire.write_all(&[kind])?;
        wire.write_all(payload)?;
        wire.flush()?;
        Ok(())
    }

    // Read from the virtual interface, independently of the application.
    // This diagnostic reply includes only the link state and packet counts.
    fn counters() -> Result<Vec<u8>> {
        let read = |file: &str| -> Result<u64> {
            Ok(read_to_string(Path::new("/sys/class/net/eth0").join(file))?
                .trim()
                .parse()?)
        };
        Ok(serde_json::to_vec(&serde_json::json!({
            "carrier": read("carrier")?,
            "rx": read("statistics/rx_packets")?,
            "tx": read("statistics/tx_packets")?,
            "rx_dropped": read("statistics/rx_dropped")?,
            "tx_dropped": read("statistics/tx_dropped")?,
        }))?)
    }

    fn serve(wire: &mut File) -> Result<()> {
        let mut daemon = Daemon::start()?;
        reply(wire, b'R', b"ready")?;
        loop {
            let msg = read_frame(wire, MAX_FRAME)?;
            match msg.as_slice() {
                b"B" => {
                    drop(daemon);
                    daemon = Daemon::start()?;
                    reply(wire, b'R', b"restarted")?;
                }
                b"Q" => return Ok(()),
                b"D" => reply(wire, b'D', &counters()?)?,
                [b'C', payload @ ..] if !payload.is_empty() => {
                    let mut conn = UnixStream::connect(CONTROL)?;
                    conn.set_read_timeout(Some(Duration::from_secs(90)))?;
                    conn.write_all(&(payload.len() as u32).to_be_bytes())?;
                    conn.write_all(payload)?;
                    let response = read_frame(&mut conn, MAX_FRAME - 1)?;
                    reply(wire, b'C', &response)?;
                }
                _ => bail!("unexpected test frame"),
            }
        }
    }

    pub fn run() -> Result<()> {
        ensure!(
            Path::new("/.lan-rehearsal").is_file()
                && !Path::new("/.kithrail-guest").exists()
                && Path::new("/sys/class/net/eth0").exists()
                && Path::new("/sys/class/net/lo").exists()
                && read_dir("/sys/class/net")?.count() == 2,
            "expected a dedicated test peer"
        );
        let entry = read_dir("/sys/class/virtio-ports")?
            .filter_map(Result::ok)
            .find(|ent| {
                read_to_string(ent.path().join("name")).is_ok_and(|s| s.trim() == "lab-control")
            })
            .context("missing test controller")?;
        let mut wire = OpenOptions::new()
            .read(true)
            .write(true)
            .open(Path::new("/dev").join(entry.file_name()))?;
        // SAFETY: PID 1 starts this single-threaded fixture as root. Drop
        // supplementary groups and both IDs before accepting any input.
        unsafe {
            ensure!(
                libc::setgroups(0, std::ptr::null()) == 0
                    && libc::setgid(1000) == 0
                    && libc::setuid(1000) == 0,
                "drop test permissions"
            );
        }
        if let Err(err) = serve(&mut wire) {
            let _ = reply(&mut wire, b'E', err.to_string().as_bytes());
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    fixture::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {}
