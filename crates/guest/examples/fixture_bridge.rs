//! A byte relay only for a networkless QEMU test overlay. It is excluded
//! from the production guest. It neither stores the key nor handles tool calls.
#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use kithrail_protocol::{MAX_FRAME, PORT, read_frame};
    use std::{
        fs::{File, OpenOptions},
        io::Write,
        os::fd::{AsRawFd, FromRawFd},
        path::Path,
        time::Duration,
    };
    ensure!(
        Path::new("/.kithrail-guest").is_file() && Path::new("/.tcg-test").is_file(),
        "not a test overlay"
    );
    let entry = std::fs::read_dir("/sys/class/virtio-ports")?
        .filter_map(Result::ok)
        .find(|ent| {
            std::fs::read_to_string(ent.path().join("name")).is_ok_and(|s| s.trim() == "fixture")
        })
        .context("missing fixture port")?;
    let mut port = OpenOptions::new()
        .read(true)
        .write(true)
        .open(Path::new("/dev").join(entry.file_name()))?;
    // SAFETY: shed privileges permanently. This UID is distinct from both
    // root and the task worker. No other device or filesystem access is needed.
    unsafe {
        ensure!(
            libc::setgroups(0, std::ptr::null()) == 0
                && libc::setgid(999) == 0
                && libc::setuid(999) == 0,
            "drop relay privileges"
        );
        ensure!(
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0,
            "restrict relay"
        );
    }
    eprintln!("Fixture port open");
    let mut peer = loop {
        // SAFETY: use one owned descriptor for the VM's loopback socket.
        let raw =
            unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
        ensure!(raw >= 0, "missing vsock");
        let socket = unsafe { File::from_raw_fd(raw) };
        let mut addr: libc::sockaddr_vm = unsafe { std::mem::zeroed() };
        addr.svm_family = libc::AF_VSOCK as _;
        addr.svm_cid = 1;
        addr.svm_port = PORT;
        if unsafe {
            libc::connect(
                socket.as_raw_fd(),
                (&addr as *const libc::sockaddr_vm).cast(),
                std::mem::size_of_val(&addr) as _,
            )
        } == 0
        {
            break socket;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    fn forward(src: &mut File, dst: &mut File) -> anyhow::Result<()> {
        let bytes = read_frame(src, MAX_FRAME)?;
        dst.write_all(&(bytes.len() as u32).to_be_bytes())?;
        dst.write_all(&bytes)?;
        Ok(())
    }
    port.write_all(b"KITHRAIL-TCG-1\n")?;
    eprintln!("Fixture channel established");
    loop {
        forward(&mut port, &mut peer)?;
        forward(&mut peer, &mut port)?;
    }
}
#[cfg(not(target_os = "linux"))]
fn main() {}
