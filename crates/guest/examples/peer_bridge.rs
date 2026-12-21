//! Trusted peer compatibility test, separate from the task guest. This program
//! runs only as the init helper in the networkless x86 test appliance. It
//! connects one Linux loopback endpoint to one native test endpoint. It never
//! accepts a destination address from a datagram or a command from a peer.
#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context, Result, ensure};
    use kithrail_protocol::{MAX_FRAME, read_frame};
    use std::{
        fs::{File, OpenOptions, read_to_string},
        io::Write,
        net::{Ipv4Addr, UdpSocket},
        os::unix::net::UnixStream,
        path::Path,
        process::{Command, Stdio},
        sync::{Arc, Mutex, mpsc},
        thread,
        time::Duration,
    };

    type Wire = Arc<Mutex<File>>;
    fn reply(wire: &Wire, kind: u8, bytes: &[u8]) -> Result<()> {
        ensure!(bytes.len() < MAX_FRAME, "oversized test message");
        let mut out = wire.lock().unwrap();
        out.write_all(&((bytes.len() + 1) as u32).to_be_bytes())?;
        out.write_all(&[kind])?;
        out.write_all(bytes)?;
        out.flush()?;
        Ok(())
    }

    ensure!(
        Path::new("/.kithrail-guest").is_file()
            && Path::new("/.test-peer").is_file()
            && Path::new("/sys/class/net/lo").exists()
            && std::fs::read_dir("/sys/class/net")?.count() == 1,
        "refusing to run outside isolated peer fixture"
    );
    let settings = read_to_string("/.test-peer")?;
    let args: Vec<&str> = settings.split_whitespace().collect();
    ensure!(args.len() == 3, "fixture arguments");
    let remote = args[0].parse::<u16>()?;
    let local = args[1].parse::<u16>()?;
    ensure!(
        remote >= 1024 && local >= 1024 && remote != local,
        "invalid local test port"
    );
    let clock = libc::timespec {
        tv_sec: args[2].parse()?,
        tv_nsec: 0,
    };
    let entry = std::fs::read_dir("/sys/class/virtio-ports")?
        .filter_map(Result::ok)
        .find(|ent| read_to_string(ent.path().join("name")).is_ok_and(|s| s.trim() == "test-peer"))
        .context("missing test channel")?;
    let mut reader = OpenOptions::new()
        .read(true)
        .write(true)
        .open(Path::new("/dev").join(entry.file_name()))?;
    // SAFETY: only the networkless VM's own clock is set. Permanently drop
    // all privileges before reading any data or starting the Linux daemon.
    unsafe {
        ensure!(
            libc::clock_settime(libc::CLOCK_REALTIME, &clock) == 0,
            "initialize test clock"
        );
        ensure!(
            libc::setgroups(0, std::ptr::null()) == 0
                && libc::setgid(1000) == 0
                && libc::setuid(1000) == 0,
            "drop test permissions"
        );
    }
    let socket = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, remote))?);
    let wire = Arc::new(Mutex::new(reader.try_clone()?));
    let sock = socket.clone();
    let sender = wire.clone();
    thread::spawn(move || {
        let mut data = [0u8; 65536];
        while let Ok((len, src)) = sock.recv_from(&mut data) {
            if src.port() == local
                && src.ip() == Ipv4Addr::LOCALHOST
                && reply(&sender, b'U', &data[..len]).is_err()
            {
                break;
            }
        }
    });
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(2);
    thread::spawn(move || {
        let sender = wire.clone();
        let service = move || -> Result<()> {
            let start = || -> Result<std::process::Child> {
                let mut child = Command::new("/sbin/kithraild")
                    .args(["serve", "--loopback", "--port", &local.to_string()])
                    .current_dir("/tmp")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .spawn()?;
                for _ in 0..600 {
                    ensure!(child.try_wait()?.is_none(), "Linux daemon exited");
                    if UnixStream::connect("/tmp/node/control.sock").is_ok() {
                        return Ok(child);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                anyhow::bail!("Linux control endpoint timed out");
            };
            let mut child = start()?;
            reply(&sender, b'R', b"ready")?;
            for msg in rx {
                match msg[0] {
                    b'B' => {
                        child.kill()?;
                        child.wait()?;
                        child = start()?;
                        reply(&sender, b'R', b"restarted")?;
                    }
                    b'C' => {
                        let mut conn = UnixStream::connect("/tmp/node/control.sock")?;
                        conn.set_read_timeout(Some(Duration::from_secs(90)))?;
                        conn.write_all(&((msg.len() - 1) as u32).to_be_bytes())?;
                        conn.write_all(&msg[1..])?;
                        reply(&sender, b'C', &read_frame(&mut conn, MAX_FRAME - 1)?)?;
                    }
                    _ => anyhow::bail!("invalid test control"),
                }
            }
            Ok(())
        };
        if let Err(e) = service() {
            let _ = reply(&wire, b'E', e.to_string().as_bytes());
        }
    });
    loop {
        let msg = read_frame(&mut reader, MAX_FRAME)?;
        match msg.first() {
            Some(b'U') if (2..=65508).contains(&msg.len()) => {
                socket.send_to(&msg[1..], (Ipv4Addr::LOCALHOST, local))?;
            }
            Some(b'C' | b'B') => tx.try_send(msg)?,
            Some(b'Q') => return Ok(()),
            _ => anyhow::bail!("invalid test peer envelope"),
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
