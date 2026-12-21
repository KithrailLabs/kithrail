//! The unprivileged daemon speaks to a socket-activated host service. No
//! caller-supplied filename, program, uid, kernel option or command is used
//! by the privileged process. The operator installs one fixed image.
use anyhow::{Context, Result, bail, ensure};
use kithrail_isolation::{Boot, Limits, hash_path};
use kithrail_protocol::{PORT, frame};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt, chown},
        net::UnixStream,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const IMAGE: &str = "/var/lib/kithrail/image";
const BASE: &str = "/var/lib/kithrail/jails";
const FIRECRACKER: &str = "/usr/local/libexec/kithrail/firecracker";
const JAILER: &str = "/usr/local/libexec/kithrail/jailer";

pub fn run(boot: Boot) -> Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        let mut conn = UnixStream::connect("/run/kithrail-guest.sock")
            .context("kithrail-guest.socket is unavailable")?;
        conn.write_all(&frame(&serde_json::to_vec(&boot)?, 16384)?)?;
        return super::bridge(conn);
    }
    ensure!(
        std::env::args().nth(1).as_deref() == Some("--socket-service"),
        "only use the root worker through systemd"
    );
    launch(boot)
}

fn secured(path: &Path) -> Result<()> {
    for parent in path.ancestors() {
        let m = fs::symlink_metadata(parent)?;
        ensure!(
            !m.is_symlink() && m.uid() == 0 && m.mode() & 0o022 == 0,
            "unsafe privileged path {}",
            parent.display()
        );
    }
    Ok(())
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HostPolicy {
    uid_start: u32,
    slots: u16,
    limits: Limits,
    kernel_sha256: String,
    initrd_sha256: String,
    tools_sha256: Option<String>,
}

struct Running {
    process: Child,
    group: PathBuf,
}
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_dir(&self.group);
    }
}
// The slot lock serializes recovery with all launchers that could reuse
// this UID. A killed supervisor can leave a Firecracker process running
// briefly while systemd tears down its old cgroup. Never reuse a live slot.
fn reap_slot(base: &Path, uid: u32) -> Result<bool> {
    let prefix = format!("job-{uid}-");
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().filter(|n| n.starts_with(&prefix)) else {
            continue;
        };
        let dir = entry.path();
        ensure!(
            entry.file_type()?.is_dir() && entry.metadata()?.uid() == 0,
            "unsafe guest directory"
        );
        let lease = dir.join("kithrail-lease");
        if !lease.try_exists()? {
            continue;
        }
        secured(&lease)?;
        let parent = fs::read_to_string(lease)?;
        ensure!(
            parent
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".."))
                && parent
                    .rsplit('/')
                    .next()
                    .is_some_and(|n| n.starts_with("kithrail-guest@") && n.ends_with(".service")),
            "invalid guest lease"
        );
        let group = Path::new("/sys/fs/cgroup").join(&parent).join(id);
        match fs::read_to_string(group.join("cgroup.events")) {
            Ok(data) if data.lines().any(|l| l == "populated 0") => {
                let _ = fs::remove_dir(&group);
            }
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        // The lease and outer directory remain root-only. remove_dir_all
        // does not follow symlinks that might be present in the jail root.
        fs::remove_dir_all(&dir)?;
    }
    Ok(true)
}
fn slot(policy: &HostPolicy) -> Result<(File, u32)> {
    ensure!(
        (1..=64).contains(&policy.slots) && (1000..=2_000_000_000).contains(&policy.uid_start),
        "invalid jail uid pool"
    );
    for n in 0..policy.slots {
        let uid = policy.uid_start + u32::from(n);
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(Path::new(BASE).join(format!("slot-{uid}")))?;
        if file.try_lock().is_ok() && reap_slot(Path::new(BASE), uid)? {
            return Ok((file, uid));
        }
    }
    bail!("no available jail slots")
}
fn control_socket() -> Result<UnixStream> {
    use std::os::fd::FromRawFd;
    // SAFETY: the duplicate is owned by this stream. fd 0 is still used by
    // the framed bridge. systemd provides a connected Unix socket.
    let fd = unsafe { libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 3) };
    ensure!(fd >= 0, "cannot duplicate service socket");
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    stream
        .peer_addr()
        .context("expected a connected service socket")?;
    Ok(stream)
}
pub fn prepare_control() -> Result<()> {
    if unsafe { libc::geteuid() } == 0 {
        ensure!(
            std::env::args().nth(1).as_deref() == Some("--socket-service"),
            "the privileged launcher requires systemd"
        );
        control_socket()?.set_read_timeout(Some(Duration::from_secs(10)))?;
    }
    Ok(())
}

fn delegated_group() -> Result<String> {
    let groups = fs::read_to_string("/proc/self/cgroup")?;
    let group = groups
        .lines()
        .find_map(|s| s.strip_prefix("0::/"))
        .context("cgroups v2 required")?;
    let parts = group.split('/').collect::<Vec<_>>();
    ensure!(
        parts.iter().all(|s| !matches!(*s, "" | "." | ".."))
            && parts
                .last()
                .is_some_and(|s| s.starts_with("kithrail-guest@") && s.ends_with(".service")),
        "guest launcher needs its own delegated systemd service"
    );
    let root = Path::new("/sys/fs/cgroup").join(group);
    let controllers = fs::read_to_string(root.join("cgroup.controllers"))?;
    ensure!(
        ["memory", "cpu", "pids"]
            .iter()
            .all(|name| controllers.split_whitespace().any(|s| s == *name)),
        "missing delegated CPU, memory or process control"
    );
    // Keep all processes inside the per-connection unit. With the supervisor
    // in a leaf cgroup, domain controllers can be enabled on its parent.
    let supervisor = root.join("supervisor");
    fs::create_dir(&supervisor)?;
    fs::write(
        supervisor.join("cgroup.procs"),
        std::process::id().to_string(),
    )?;
    fs::write(root.join("cgroup.subtree_control"), "+cpu +memory +pids")?;
    Ok(group.to_owned())
}
fn disconnected(socket: &UnixStream, millis: i32) -> bool {
    use std::os::fd::AsRawFd;
    let mut poll = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: poll borrows one valid entry for this call only.
    let status = unsafe { libc::poll(&mut poll, 1, millis) };
    (status < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted)
        || poll.revents & (libc::POLLHUP | libc::POLLRDHUP | libc::POLLERR | libc::POLLNVAL) != 0
}
// Reserve the maximum writable exposure under a host-wide lock. A sparse
// file alone lets simultaneous launches promise the same free blocks.
fn reserve_disk(disk: &Path, boot: &Boot, max: &Limits) -> Result<()> {
    use std::os::fd::AsRawFd;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(Path::new(BASE).join("disk-allocation"))?;
    lock.lock()?;
    let keep = u64::from(max.min_free_mib);
    ensure!(
        kithrail_isolation::free_mib(Path::new(BASE))? >= u64::from(boot.disk_mib) + keep,
        "insufficient host storage"
    );
    let file = File::create_new(disk)?;
    let bytes = i64::from(boot.disk_mib) * 1048576;
    // SAFETY: a new regular file owned by this supervisor, offset 0 and
    // length checked against the host policy before any call to this helper.
    if unsafe { libc::fallocate(file.as_raw_fd(), 0, 0, bytes) } != 0 {
        return Err(std::io::Error::last_os_error()).context("unable to reserve guest storage");
    }
    ensure!(
        file.metadata()?.len() == bytes as u64
            && kithrail_isolation::free_mib(Path::new(BASE))? >= keep,
        "insufficient storage after disk reservation"
    );
    Ok(())
}

fn launch(boot: Boot) -> Result<()> {
    let control = control_socket()?;
    let parent = delegated_group()?;
    for path in [
        "/etc/kithrail/jailer.json",
        BASE,
        IMAGE,
        JAILER,
        FIRECRACKER,
    ] {
        secured(Path::new(path))?
    }
    let policy: HostPolicy = serde_json::from_slice(&fs::read("/etc/kithrail/jailer.json")?)?;
    let max = &policy.limits;
    max.check()?;
    ensure!(
        boot.memory_mib <= max.memory_mib
            && boot.disk_mib <= max.disk_mib
            && boot.cores <= max.cores
            && boot.pids <= max.pids
            && boot.seconds <= max.seconds,
        "host resource ceiling exceeded"
    );
    let (_guard, uid) = slot(&policy)?;
    ensure!(
        kithrail_isolation::free_mib(Path::new(BASE))?
            >= u64::from(boot.disk_mib) + u64::from(max.min_free_mib),
        "insufficient storage"
    );
    // This host directory is private to the root service. The jail only sees root/.
    let dir = tempfile::Builder::new()
        .prefix(&format!("job-{uid}-"))
        .tempdir_in(BASE)?;
    let mut marker = File::create_new(dir.path().join("kithrail-lease"))?;
    marker.write_all(parent.as_bytes())?;
    marker.sync_all()?;
    drop(marker);
    let id = dir.path().file_name().unwrap().to_str().unwrap();
    let jail = dir.path().join("firecracker").join(id).join("root");
    fs::create_dir_all(&jail)?;
    let layer = |source: &str, expected: &str| -> Result<()> {
        let src = Path::new(IMAGE).join(source);
        secured(&src)?;
        ensure!(hash_path(&src)? == expected, "untrusted operator image");
        // A single read-only inode is shared between jails, never writable by their UIDs.
        ensure!(
            fs::metadata(&src)?.mode() & 0o004 != 0,
            "image must be world-readable inside its private directory"
        );
        fs::hard_link(src, jail.join(source))?;
        Ok(())
    };
    layer("kernel", &policy.kernel_sha256)?;
    layer("initramfs.gz", &policy.initrd_sha256)?;
    let disk = jail.join("work.raw");
    reserve_disk(&disk, &boot, max)?;
    chown(&disk, Some(uid), Some(uid))?;
    fs::set_permissions(&disk, fs::Permissions::from_mode(0o600))?;
    let mut drives = vec![
        serde_json::json!({"drive_id":"work","path_on_host":"/work.raw","is_root_device":false,"is_read_only":false}),
    ];
    if boot.tools.is_some() {
        layer(
            "tools.ext4",
            policy
                .tools_sha256
                .as_deref()
                .context("no toolchain allowed")?,
        )?;
        drives.push(serde_json::json!({"drive_id":"tools","path_on_host":"/tools.ext4","is_root_device":false,"is_read_only":true}));
    }
    let config = serde_json::json!({
        "boot-source":{"kernel_image_path":"/kernel","initrd_path":"/initramfs.gz","boot_args":format!("{} pci=off",boot.command_line("ttyS0"))},
        "machine-config":{"vcpu_count":boot.cores,"mem_size_mib":boot.memory_mib,"smt":false},
        "drives":drives,
        "vsock":{"guest_cid":3,"uds_path":"/guest.sock"}
    });
    let config_path = jail.join("config.json");
    fs::write(&config_path, serde_json::to_vec(&config)?)?;
    fs::set_permissions(config_path, fs::Permissions::from_mode(0o444))?;
    let mut cmd = Command::new(JAILER);
    cmd.env_clear()
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["--id", id, "--exec-file", FIRECRACKER, "--chroot-base-dir"])
        .arg(dir.path())
        .args([
            "--uid",
            &uid.to_string(),
            "--gid",
            &uid.to_string(),
            "--cgroup-version",
            "2",
            "--parent-cgroup",
            &parent,
            "--cgroup",
            &format!(
                "memory.max={}",
                (u64::from(boot.memory_mib) + 128) * 1048576
            ),
            "--cgroup",
            &format!("cpu.max={} 100000", u32::from(boot.cores) * 100000),
            "--cgroup",
            "pids.max=128",
            "--resource-limit",
            "no-file=1024",
            "--",
            "--no-api",
            "--config-file",
            "/config.json",
        ]);
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut running = Running {
        process: cmd.spawn()?,
        group: Path::new("/sys/fs/cgroup").join(&parent).join(id),
    };
    let deadline = Instant::now() + Duration::from_secs(35);
    let mut conn = loop {
        ensure!(!disconnected(&control, 0), "execution interrupted");
        if let Some(status) = running.process.try_wait()? {
            bail!("guest launcher exited before boot ({status})")
        }
        ensure!(
            Instant::now() < deadline,
            "timed out waiting for Firecracker"
        );
        if let Ok(mut c) = UnixStream::connect(jail.join("guest.sock")) {
            c.set_read_timeout(Some(Duration::from_secs(3)))?;
            writeln!(c, "CONNECT {PORT}")?;
            let mut line = Vec::new();
            let mut byte = [0];
            while line.len() < 40 && c.read_exact(&mut byte).is_ok() && byte[0] != b'\n' {
                line.push(byte[0]);
            }
            if line.starts_with(b"OK ") {
                break c;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let duration = Duration::from_secs(boot.seconds as u64);
    conn.set_read_timeout(Some(duration))?;
    conn.set_write_timeout(Some(duration))?;
    control.set_read_timeout(Some(duration))?;
    control.set_write_timeout(Some(duration))?;
    // A command may be blocked in guest I/O when the owner returns. Watch
    // the control socket independently and break both reads on cancellation.
    let guest = conn.try_clone()?;
    let finished = std::sync::atomic::AtomicBool::new(false);
    let deadline = Instant::now() + duration;
    std::thread::scope(|threads| {
        use std::sync::atomic::Ordering;
        threads.spawn(|| {
            while !finished.load(Ordering::Acquire) {
                if Instant::now() >= deadline || disconnected(&control, 100) {
                    let _ = guest.shutdown(std::net::Shutdown::Both);
                    let _ = control.shutdown(std::net::Shutdown::Both);
                    break;
                }
            }
        });
        let result = super::bridge(&mut conn);
        finished.store(true, Ordering::Release);
        result
    })
}
