//! Only in the disposable x86 emulator test overlay. Never install this in
//! the guest image or expose it over a host transport.
#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    use anyhow::ensure;
    use kithrail_protocol::*;
    use std::{
        fs::{self, File},
        io::Write,
        os::fd::{AsRawFd, FromRawFd},
        path::Path,
        time::Duration,
    };
    ensure!(
        Path::new("/.kithrail-guest").is_file() && Path::new("/.test-layer").is_file(),
        "expected the emulator test overlay"
    );
    let key = *blake3::Hash::from_hex(fs::read_to_string("/.test-layer")?)?.as_bytes();
    // SAFETY: the test needs no privilege after the launcher loads the
    // loopback driver. No files or mounts on the physical host are available.
    unsafe {
        ensure!(
            libc::setgroups(0, std::ptr::null()) == 0
                && libc::setgid(1000) == 0
                && libc::setuid(1000) == 0,
            "drop test privileges"
        );
    }
    let mut conn = loop {
        // SAFETY: use a fresh owned descriptor and an initialized sockaddr_vm.
        let raw =
            unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
        ensure!(raw >= 0, "vsock unavailable");
        let fd = unsafe { File::from_raw_fd(raw) };
        let mut addr: libc::sockaddr_vm = unsafe { std::mem::zeroed() };
        addr.svm_family = libc::AF_VSOCK as _;
        addr.svm_cid = 1; // VMADDR_CID_LOCAL
        addr.svm_port = PORT;
        let rc = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&addr as *const libc::sockaddr_vm).cast(),
                std::mem::size_of_val(&addr) as _,
            )
        };
        if rc == 0 {
            break fd;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut seq = 0u64;
    let mut queried = Vec::new();
    let mut call = |mut cmd: Request| -> anyhow::Result<Reply> {
        loop {
            conn.write_all(&authenticated(&key, seq * 2, &cmd)?)?;
            let reply: Reply = open(&key, seq * 2 + 1, &read_frame(&mut conn, MAX_FRAME)?)?;
            seq += 1;
            match reply {
                Reply::Fetch { file, offset } => {
                    ensure!(file == 1 && offset == 0, "unexpected file requested");
                    queried.push(file);
                    cmd = Request::SourceBlock {
                        data: b64(b"original\n"),
                    };
                }
                other => return Ok(other),
            }
        }
    };
    ensure!(
        matches!(call(Request::Hello)?,Reply::Hello{arch,uid:1000,..} if arch=="x86_64"),
        "bad startup"
    );
    let files = vec![
        SourceFile {
            path: "demo/unused".into(),
            size: 16_777_216,
            executable: false,
        },
        SourceFile {
            path: "demo/ticket".into(),
            size: 9,
            executable: false,
        },
    ];
    ensure!(
        matches!(
            call(Request::Sources {
                start: 0,
                files: files.clone(),
                last: true
            })?,
            Reply::Ok
        ),
        "could not supply manifest"
    );
    ensure!(
        matches!(
            call(Request::Sources {
                start: 0,
                files,
                last: true
            })?,
            Reply::Error { .. }
        ),
        "manifest could be replaced"
    );
    let check = r#"test "$(id -u)" = 1000
test -z "$(cat /proc/cmdline)"
test ! -r /run/private/inputs/demo/ticket
test ! -r /run/private/drive/upper/demo/ticket
test "$(cat ticket)" = original
echo updated >>ticket
rm unused
test ! -e unused
test -f ticket
cat ticket"#;
    let reply = call(Request::Check {
        cwd: "demo".into(),
        argv: vec!["/bin/sh".into(), "-ec".into(), check.into()],
    })?;
    ensure!(
        matches!(&reply,Reply::Check{code:0,stdout,..} if stdout=="original\nupdated\n"),
        "bad guest check {reply:?}"
    );
    let result = call(Request::Read {
        path: "demo/ticket".into(),
        offset: 0,
        limit: CHUNK,
    })?;
    ensure!(
        matches!(result,Reply::File{size:17,data} if unb64(&data)?==b"original\nupdated\n"),
        "wrong writable content"
    );
    ensure!(
        matches!(call(Request::Finish)?, Reply::Ok),
        "unexpected finish"
    );
    ensure!(queried == [1], "unexpected source reads");
    println!("Kithrail x86 source layer passed with private changes");
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Only runs in the x86 test overlay");
}
