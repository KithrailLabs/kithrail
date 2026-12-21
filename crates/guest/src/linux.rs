use crate::capture::drain;
use anyhow::{Context, Result, ensure};
use std::sync::{Arc, Mutex};
#[path = "layer.rs"]
mod layer;

struct Wire {
    conn: fs::File,
    key: [u8; 32],
    seq: u64,
}
impl Wire {
    fn respond(&mut self, value: &Reply) -> Result<()> {
        self.conn
            .write_all(&authenticated(&self.key, self.seq * 2 + 1, value)?)?;
        self.seq += 1;
        Ok(())
    }
    fn receive(&mut self) -> Result<Request> {
        ensure!(self.seq < 1_000_000, "guest request count exceeded");
        open(
            &self.key,
            self.seq * 2,
            &read_frame(&mut self.conn, MAX_FRAME)?,
        )
    }
}
use kithrail_protocol::*;
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[path = "display.rs"]
mod display;
#[path = "studio.rs"]
mod studio;

fn listener() -> Result<OwnedFd> {
    // SAFETY: the kernel receives an initialized sockaddr_vm, and ownership
    // of each successful socket is immediately transferred to an OwnedFd.
    unsafe {
        let raw = libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        if raw < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let fd = OwnedFd::from_raw_fd(raw);
        let mut a: libc::sockaddr_vm = std::mem::zeroed();
        a.svm_family = libc::AF_VSOCK as _;
        a.svm_cid = libc::VMADDR_CID_ANY;
        a.svm_port = PORT;
        if libc::bind(
            raw,
            (&a as *const libc::sockaddr_vm).cast(),
            std::mem::size_of_val(&a) as _,
        ) != 0
            || libc::listen(raw, 1) != 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(fd)
    }
}
fn setting<'a>(args: &'a str, name: &str) -> Result<&'a str> {
    args.split_whitespace()
        .find_map(|s| s.strip_prefix(name))
        .context("missing guest boot setting")
}
#[cfg(target_env = "musl")]
type Resource = libc::c_int;
#[cfg(not(target_env = "musl"))]
type Resource = libc::__rlimit_resource_t;
fn limit(resource: Resource, value: u64) -> Result<()> {
    let b = libc::rlimit {
        rlim_cur: value as _,
        rlim_max: value as _,
    };
    if unsafe { libc::setrlimit(resource, &b) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub fn serve() -> Result<()> {
    ensure!(
        std::process::id() == 1 && Path::new("/.kithrail-guest").is_file(),
        "expected Kithrail guest init"
    );
    let boot = fs::read_to_string("/proc/cmdline")?;
    let key = *blake3::Hash::from_hex(setting(&boot, "kithrail.key=")?)?.as_bytes();
    let pids = setting(&boot, "kithrail.pids=")?.parse::<u64>()?;
    let listener = listener()?;
    ensure!(
        Command::new("/bin/mount")
            .args(["-o", "bind", "/dev/null", "/proc/cmdline"])
            .status()?
            .success(),
        "cannot hide boot credentials"
    );
    // Mount only guest-owned virtual devices before dropping privilege.
    // No manifest or project data is accepted until after the UID change.
    let inputs = if setting(&boot, "kithrail.layer=").ok() == Some("1") {
        Some(layer::Layer::mount()?)
    } else {
        None
    };
    limit(libc::RLIMIT_CORE, 0)?;
    limit(libc::RLIMIT_NOFILE, 1024)?;
    limit(libc::RLIMIT_NPROC, pids.clamp(8, 4096))?;
    // No guest command ever runs as root, including repository build scripts.
    unsafe {
        ensure!(
            libc::setgroups(0, std::ptr::null()) == 0
                && libc::setgid(1000) == 0
                && libc::setuid(1000) == 0,
            "cannot drop guest privileges"
        );
        ensure!(
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0,
            "cannot restrict guest"
        );
        ensure!(
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0,
            "cannot protect guest controller"
        );
        libc::umask(0o077);
    }
    std::env::set_current_dir("/work")?;
    fs::create_dir_all("/work/.home/tmp")?;
    let marker = Path::new("/work/.home/.writable");
    fs::write(marker, b"ok")?;
    fs::remove_file(marker)?;
    ensure!(
        unsafe { libc::getuid() } == 1000 && !Path::new("/sys/class/net/eth0").exists(),
        "unexpected guest configuration"
    );
    eprintln!("Kithrail ready: private disk, unprivileged worker, vsock port {PORT}");
    let raw = unsafe {
        libc::accept4(
            listener.as_raw_fd(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            libc::SOCK_CLOEXEC,
        )
    };
    ensure!(raw >= 0, "vsock accept failed");
    let conn = unsafe { fs::File::from_raw_fd(raw) };
    drop(listener);
    let wire = Arc::new(Mutex::new(Wire { conn, key, seq: 0 }));
    if let Some(inputs) = &inputs {
        inputs.connect(wire.clone())?;
    }
    let mut viewer = None;
    let mut guard = crate::guard::Guard::default();
    let mut req = wire.lock().unwrap().receive()?;
    ensure!(matches!(req, Request::Hello), "expected handshake");
    loop {
        let finished = matches!(req, Request::Finish);
        let response = match req {
            Request::Sources { start, files, last } => inputs
                .as_ref()
                .context("no source layer")?
                .append(start, files, last),
            Request::Protect { paths } => guard.add(paths, safe),
            Request::Check { .. } | Request::Visual { .. } => {
                guard.run(matches!(req, Request::Visual { .. }), safe, || {
                    act(req, &mut viewer)
                })
            }
            _ => act(req, &mut viewer),
        };
        let reply = response.unwrap_or_else(|e| Reply::Error {
            message: e.to_string().chars().take(1024).collect(),
        });
        // While a command is executing the file server can request blocks.
        // Serialize its nested exchanges and retain the lock between a final
        // response and the next command, even for tools with background work.
        let mut socket = wire.lock().unwrap();
        socket.respond(&reply)?;
        if finished {
            loop {
                unsafe {
                    libc::pause();
                }
            }
        }
        req = socket.receive()?;
    }
}
fn safe(s: &str) -> Result<PathBuf> {
    ensure!(
        s.len() <= 1024
            && !s.is_empty()
            && !s.contains(['\\', ':', '\0'])
            && !s.starts_with(".home"),
        "invalid guest path"
    );
    let mut path = PathBuf::from("/work");
    for part in s.split('/') {
        ensure!(
            !matches!(part, "." | ".." | "") && !part.eq_ignore_ascii_case(".git"),
            "path traversal denied"
        );
        path.push(part);
        ensure!(!path.is_symlink(), "symlink denied");
    }
    Ok(path)
}
fn cmd(cwd: &str, argv: &[String]) -> Result<Command> {
    ensure!(!argv.is_empty() && argv.len() <= 128, "invalid command");
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..])
        .current_dir(safe(cwd)?)
        .env_clear()
        .env("PATH", "/opt/tools/bin:/usr/local/bin:/usr/bin:/bin")
        .env("HOME", "/work/.home")
        .env("TMPDIR", "/work/.home/tmp")
        .env("CARGO_HOME", "/work/.home/cargo")
        .env("CARGO_NET_OFFLINE", "true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LANG", "C.UTF-8")
        .env("LD_LIBRARY_PATH", "/opt/tools/lib:/opt/tools/lib64")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("GODOT", "/opt/tools/bin/godot")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if Path::new("/opt/tools/gnu/usr/lib").is_dir() {
        c.env_remove("LD_LIBRARY_PATH")
            .env("FONTCONFIG_FILE", "/opt/tools/gnu/fonts.conf")
            .env("GODOT_SILENCE_ROOT_WARNING", "1")
            .env("XDG_RUNTIME_DIR", "/work/.home/tmp")
            .env("LANG", "C.UTF-8");
    }
    if Path::new("/opt/tools/bin/rust-lld").is_file() {
        let target = std::env::consts::ARCH.to_ascii_uppercase();
        c.env(
            format!("CARGO_TARGET_{target}_UNKNOWN_LINUX_MUSL_LINKER"),
            "rust-lld",
        )
        .env("RUSTFLAGS", "-Lnative=/usr/lib");
    }
    Ok(c)
}
fn act(req: Request, viewer: &mut Option<studio::Viewer>) -> Result<Reply> {
    match req {
        Request::Sources { .. } | Request::SourceBlock { .. } | Request::Protect { .. } => {
            anyhow::bail!("unexpected source message")
        }
        Request::CompileProp { recipe } => Ok(Reply::Vertices {
            data: b64(&crate::prop::compile(&recipe)?),
        }),
        Request::Hello => Ok(Reply::Hello {
            os: "linux".into(),
            arch: std::env::consts::ARCH.into(),
            uid: unsafe { libc::geteuid() },
        }),
        Request::Finish => Ok(Reply::Ok),
        Request::Write {
            path,
            offset,
            data,
            executable,
        } => {
            let path = safe(&path)?;
            let bytes = unb64(&data)?;
            ensure!(bytes.len() <= CHUNK, "chunk too large");
            fs::create_dir_all(path.parent().unwrap())?;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(offset == 0)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)?;
            ensure!(
                f.metadata()?.is_file() && f.metadata()?.len() == offset,
                "unexpected offset or non-file"
            );
            f.seek(SeekFrom::Start(offset))?;
            f.write_all(&bytes)?;
            f.set_permissions(fs::Permissions::from_mode(if executable {
                0o700
            } else {
                0o600
            }))?;
            Ok(Reply::Ok)
        }
        Request::Remove { path } => {
            fs::remove_file(safe(&path)?)?;
            Ok(Reply::Ok)
        }
        Request::Read {
            path,
            offset,
            limit,
        } => {
            let mut f = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(safe(&path)?)?;
            let md = f.metadata()?;
            ensure!(md.is_file() && offset <= md.len(), "not a regular file");
            f.seek(SeekFrom::Start(offset))?;
            let mut bytes = vec![];
            f.take(limit.min(CHUNK) as u64).read_to_end(&mut bytes)?;
            Ok(Reply::File {
                data: b64(&bytes),
                size: md.len(),
            })
        }
        Request::List { path } => {
            let mut entries = fs::read_dir(safe(&path)?)?
                .take(500)
                .filter_map(|r| r.ok()?.file_name().into_string().ok())
                .collect::<Vec<_>>();
            entries.sort();
            Ok(Reply::List { entries })
        }
        Request::Visual {
            cwd,
            argv,
            capture_after_stdout,
        } => Ok(display::inspect(&cwd, &argv, capture_after_stdout)),
        Request::Check { cwd, argv } => {
            let mut child = match cmd(&cwd, &argv)?.spawn() {
                Ok(child) => child,
                Err(e) => {
                    return Ok(Reply::Check {
                        code: 127,
                        stdout: String::new(),
                        stderr: format!("Could not start {} in the guest. {e}", argv[0]),
                        truncated: false,
                    });
                }
            };
            let out = child.stdout.take().unwrap();
            let err = child.stderr.take().unwrap();
            let a = std::thread::spawn(move || drain(out));
            let b = std::thread::spawn(move || drain(err));
            let status = child.wait()?;
            let (stdout, t1) = a
                .join()
                .map_err(|_| anyhow::anyhow!("stdout capture failed"))?;
            let (stderr, t2) = b
                .join()
                .map_err(|_| anyhow::anyhow!("stderr capture failed"))?;
            Ok(Reply::Check {
                code: status.code().unwrap_or(-1),
                stdout,
                stderr,
                truncated: t1 || t2,
            })
        }
        Request::Mcp { name, arguments } => studio::Viewer::call(viewer, name, arguments),
    }
}
