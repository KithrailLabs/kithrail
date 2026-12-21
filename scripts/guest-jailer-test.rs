//! Test-only pid 1 inside a disposable x86 microvm. Exercise the shipped
//! supervisor with the upstream jailer, cgroups v2 and a small vsock stand-in.
//! Nothing here is included in the appliance or called by the real daemon.
use std::{
    fs::{self, File},
    io::{Read, Write},
    net::Shutdown,
    os::{
        fd::OwnedFd,
        unix::{
            fs::MetadataExt,
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const CG: &str = "/sys/fs/cgroup";
const BASE: &str = "/var/lib/kithrail/jails";
const EXE: &str = "/usr/local/libexec/kithrail";
const PREFIX: &str = r"system.slice/system-kithrail\x2dguest.slice";
const LIMIT: Duration = Duration::from_secs(15);
unsafe extern "C" {
    fn getuid() -> u32;
    fn getgid() -> u32;
    fn umask(mode: u32) -> u32;
}

fn send(stream: &mut UnixStream, body: &[u8]) {
    stream
        .write_all(&(body.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(body).unwrap();
}
fn recv(stream: &mut UnixStream) -> Vec<u8> {
    let mut size = [0; 4];
    stream.read_exact(&mut size).unwrap();
    let n = u32::from_be_bytes(size);
    assert!(n < 4096);
    let mut out = vec![0; n as usize];
    stream.read_exact(&mut out).unwrap();
    out
}
fn probe() {
    // These checks run *after* the actual jailer changes root and identity.
    let uid = unsafe { getuid() };
    assert_eq!(uid, 71001);
    assert_eq!(unsafe { getgid() }, uid);
    assert!(!Path::new("/etc/kithrail").exists());
    assert!(!Path::new("/proc/self").exists());
    assert!(!Path::new("/private-marker").exists());
    assert!(File::options().write(true).open("/kernel").is_err());
    assert!(File::options().write(true).open("/tools.ext4").is_err());
    assert_eq!(fs::read("/tools.ext4").unwrap(), b"test-image");
    let config = fs::read_to_string("/config.json").unwrap();
    assert!(config.contains("\"vcpu_count\":1"));
    assert!(config.contains("\"mem_size_mib\":256"));
    let tools = config
        .split(['{', '}'])
        .find(|object| object.contains("\"drive_id\":\"tools\""))
        .unwrap();
    assert!(tools.contains("\"path_on_host\":\"/tools.ext4\""));
    assert!(tools.contains("\"is_read_only\":true"));
    assert!(!config.contains("network-interfaces"));
    assert!(!config.contains("/private-marker"));
    let mut disk = File::options()
        .read(true)
        .write(true)
        .open("/work.raw")
        .unwrap();
    assert_eq!(disk.metadata().unwrap().uid(), uid);
    assert_eq!(disk.metadata().unwrap().len(), 64 << 20);
    assert!(disk.metadata().unwrap().blocks() * 512 >= 64 << 20);
    let mut first = [1; 8];
    disk.read_exact(&mut first).unwrap();
    assert_eq!(first, [0; 8]);
    disk.write_all(b"ephemeral").unwrap();
    let (mut stream, _) = UnixListener::bind("/guest.sock").unwrap().accept().unwrap();
    let mut hello = [0; 14];
    stream.read_exact(&mut hello).unwrap();
    assert_eq!(&hello, b"CONNECT 20970\n");
    stream.write_all(b"OK 1234\n").unwrap();
    assert_eq!(recv(&mut stream), b"probe");
    send(&mut stream, b"jailed");
    // The second request is deliberately interrupted in the middle of I/O.
    let _ = stream.read(&mut first);
    std::thread::sleep(Duration::from_secs(60));
}
fn limit(group: &Path, name: &str, expected: &str) {
    assert_eq!(
        fs::read_to_string(group.join(name)).unwrap().trim(),
        expected,
        "{name}"
    );
}

fn start(i: u8, cores: u16) -> (Child, UnixStream, PathBuf) {
    let unit = Path::new(CG)
        .join(PREFIX)
        .join(format!("kithrail-guest@{i}-46-1000.service"));
    fs::create_dir(&unit).unwrap();
    let (mut a, b) = UnixStream::pair().unwrap();
    let mut child = Command::new(format!("{EXE}/kithrail-vm"));
    child
        .arg("--socket-service")
        .stdin(Stdio::from(OwnedFd::from(b.try_clone().unwrap())))
        .stdout(Stdio::from(OwnedFd::from(b)));
    let mut leaf = File::options()
        .write(true)
        .open(unit.join("cgroup.procs"))
        .unwrap();
    unsafe {
        child.pre_exec(move || {
            umask(0o077);
            leaf.write_all(b"0")
        });
    }
    let child = child.spawn().unwrap();
    a.set_read_timeout(Some(LIMIT)).unwrap();
    let key = vec![7u8; 32];
    let boot = format!(
        r#"{{"kernel":"/private-marker","initrd":"/private-marker","disk":"/private-marker","tools":"/private-marker","memory_mib":256,"disk_mib":64,"cores":{cores},"pids":32,"seconds":60,"auth":{key:?},"diagnostics":false}}"#
    );
    send(&mut a, boot.as_bytes());
    (child, a, unit)
}
fn wait(mut child: Child, success: bool, seconds: u64) {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.success(), success, "{status}");
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(seconds),
            "worker did not stop"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}
fn mount(kind: &str, at: &str) {
    assert!(
        Command::new("/bin/mount")
            .args(["-t", kind, kind, at])
            .status()
            .unwrap()
            .success()
    );
}
fn parent() {
    assert_eq!(
        std::process::id(),
        1,
        "only use this test inside a disposable guest"
    );
    assert!(Path::new("/test-jailer-only").is_file());
    // initramfs starts with a world-writable root. Match the installed host.
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions("/", fs::Permissions::from_mode(0o755)).unwrap();
    mount("devtmpfs", "/dev");
    mount("proc", "/proc");
    mount("sysfs", "/sys");
    mount("cgroup2", CG);
    mount("tmpfs", "/var");
    fs::set_permissions("/var", fs::Permissions::from_mode(0o755)).unwrap();
    for name in ["", "system.slice", PREFIX] {
        let dir = Path::new(CG).join(name);
        if !name.is_empty() {
            fs::create_dir(&dir).unwrap()
        }
        fs::write(dir.join("cgroup.subtree_control"), "+cpu +memory +pids").unwrap();
    }
    fs::create_dir_all(BASE).unwrap();
    fs::create_dir_all("/var/lib/kithrail/image").unwrap();
    for name in ["kernel", "initramfs.gz", "tools.ext4"] {
        let path = Path::new("/var/lib/kithrail/image").join(name);
        fs::write(&path, b"test-image").unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms).unwrap();
    }
    println!("Testing host policy, actual jailer, cgroup limits and guest cancellation");
    let (over, _, _) = start(1, 2);
    wait(over, false, 5);
    for i in 2..5 {
        let (mut child, mut conn, unit) = start(i, 1);
        send(&mut conn, b"probe");
        assert_eq!(recv(&mut conn), b"jailed");
        let group = fs::read_dir(&unit)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_str().unwrap().starts_with("job-71001-"))
            .unwrap()
            .path();
        limit(&group, "cpu.max", "100000 100000");
        limit(&group, "pids.max", "128");
        limit(&group, "memory.max", "402653184");
        let (over, _, _) = start(i + 10, 1);
        wait(over, false, 5);
        if i == 2 {
            // Simulate an abrupt supervisor crash and the subsequent systemd
            // KillMode=control-group cleanup. Recovery must reclaim its jail.
            child.kill().unwrap();
            wait(child, false, 2);
            drop(conn);
            fs::write(unit.join("cgroup.kill"), "1").unwrap();
            let until = Instant::now() + Duration::from_secs(3);
            while !fs::read_to_string(group.join("cgroup.events"))
                .unwrap()
                .contains("populated 0")
            {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(30));
            }
            assert!(
                fs::read_dir(BASE)
                    .unwrap()
                    .flatten()
                    .any(|e| e.file_type().unwrap().is_dir())
            );
            continue;
        }
        if i == 3 {
            send(&mut conn, b"interrupt");
            std::thread::sleep(Duration::from_millis(150));
        }
        conn.shutdown(Shutdown::Both).unwrap();
        drop(conn);
        wait(child, i == 4, 3);
        assert!(!group.exists());
        assert!(
            !fs::read_dir(BASE)
                .unwrap()
                .flatten()
                .any(|e| e.file_type().unwrap().is_dir())
        );
        assert_eq!(fs::read("/private-marker").unwrap(), b"untouched");
    }
    println!("Kithrail Linux launcher validated with upstream jailer");
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}
fn main() {
    if std::process::id() == 1 {
        parent()
    } else {
        probe()
    }
}
