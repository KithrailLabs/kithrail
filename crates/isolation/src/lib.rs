use anyhow::{Context, Result, bail, ensure};
use kithrail_core::{Check, ProjectSpec, relative};
use kithrail_protocol::{CHUNK, MAX_FRAME, Reply, Request, authenticated, b64, frame, open, unb64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, Command},
    time::{Instant, timeout_at},
};
use tokio_util::sync::CancellationToken;
mod diagnose;
pub use diagnose::{GuestTest, diagnostic_config, test_guest};
mod graphics;
pub use graphics::{GraphicsTest, graphics_config, test_graphics};
mod evidence;
mod prop;
mod studio;
pub use evidence::*;
#[cfg(all(test, unix))]
mod emulated;
#[cfg(unix)]
mod lifecycle;
#[cfg(windows)]
mod lifecycle {
    use super::*;
    pub(crate) fn guard(_: &Path) -> Result<std::fs::File> {
        bail!("No isolated guest backend installed on Windows")
    }
    pub fn recover(_: &Path) -> Result<usize> {
        // Only a host which can create a guest can own its scratch space.
        Ok(0)
    }
}
mod meter;
pub use meter::{TransferMeter, TransferStatus};
mod requirements;
mod source;
pub use lifecycle::recover;
pub use requirements::{GapKind, GuestGap};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boot {
    pub kernel: PathBuf,
    pub initrd: PathBuf,
    pub tools: Option<PathBuf>,
    pub disk: PathBuf,
    pub memory_mib: u32,
    pub disk_mib: u32,
    pub cores: u16,
    pub pids: u32,
    pub seconds: u32,
    pub auth: [u8; 32],
    pub diagnostics: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub source_layer: bool,
}
impl Boot {
    pub fn check(&self) -> Result<()> {
        ensure!(
            (256..=131072).contains(&self.memory_mib)
                && (64..=524288).contains(&self.disk_mib)
                && (1..=32).contains(&self.cores)
                && (8..=4096).contains(&self.pids)
                && (5..=21600).contains(&self.seconds),
            "invalid VM sizing"
        );
        ensure!(
            self.kernel.is_absolute()
                && self.initrd.is_absolute()
                && self.disk.is_absolute()
                && self.tools.as_ref().is_none_or(|p| p.is_absolute()),
            "expected absolute image paths"
        );
        Ok(())
    }
    pub fn command_line(&self, console: &str) -> String {
        format!(
            "console={console} quiet loglevel=3 panic=1 reboot=k random.trust_cpu=on ipv6.disable=1 kithrail.key={} kithrail.pids={} kithrail.layer={}",
            hex::encode(self.auth),
            self.pids,
            u8::from(self.source_layer)
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub cores: u16,
    pub memory_mib: u32,
    pub disk_mib: u32,
    pub pids: u32,
    pub seconds: u32,
    pub transfer_mib: u32,
    pub download_mib: u32,
    pub min_free_mib: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            cores: 2,
            memory_mib: 1024,
            disk_mib: 512,
            pids: 128,
            seconds: 600,
            transfer_mib: 256,
            download_mib: 0,
            min_free_mib: 2048,
        }
    }
}
impl Limits {
    pub fn check(&self) -> Result<()> {
        ensure!(
            (256..=131072).contains(&self.memory_mib)
                && (64..=524288).contains(&self.disk_mib)
                && (1..=32).contains(&self.cores)
                && (8..=4096).contains(&self.pids)
                && (5..=21600).contains(&self.seconds),
            "choose 1–32 cores, 256–131072 MiB memory, 64–524288 MiB disk, 8–4096 processes and 5–21600 seconds"
        );
        ensure!(
            self.download_mib == 0,
            "guest network downloads are disabled. Use an approved offline layer"
        );
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub image: PathBuf,
    pub helper: PathBuf,
    pub scratch: PathBuf,
    pub limits: Limits,
    #[serde(default)]
    pub diagnostics: bool,
}
#[derive(Deserialize)]
struct Manifest {
    version: u32,
    #[serde(default)]
    source_layer: u16,
    #[serde(default)]
    protected_inputs: u16,
    #[serde(default)]
    display_cue: u16,
    arch: String,
    kernel_sha256: String,
    initrd_sha256: String,
    tools_sha256: Option<String>,
    #[serde(default)]
    toolchains: kithrail_core::Map<String>,
}

pub fn hash_path(path: &Path) -> Result<String> {
    ensure!(
        path.is_file() && !path.is_symlink(),
        "expected regular file: {}",
        path.display()
    );
    let mut f = std::fs::File::open(path)?;
    let mut sha = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let count = f.read(&mut buf)?;
        if count == 0 {
            break;
        }
        sha.update(&buf[..count]);
    }
    Ok(hex::encode(sha.finalize()))
}
#[cfg(windows)]
pub fn free_mib(dir: &Path) -> Result<u64> {
    Ok(kithrail_windows::available_bytes(dir)? / 1048576)
}
#[cfg(unix)]
pub fn free_mib(dir: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: statvfs fills a valid structure and does not retain its arguments.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((st.f_bavail as u128 * st.f_frsize as u128 / 1048576) as u64)
}
impl Config {
    /// Inspect an installation before enrollment creates the writable guest
    /// directory. Boot always repeats this with full integrity verification.
    pub fn check_image(&self, verify: bool) -> Result<()> {
        ensure!(
            cfg!(any(target_os = "macos", target_os = "linux")),
            "This node cannot host isolated guests. Connect a Linux or Apple Silicon execution peer."
        );
        self.limits.check()?;
        let image: Manifest =
            serde_json::from_slice(&std::fs::read(self.image.join("image.json"))?)?;
        ensure!(
            image.version == 1 && image.arch == std::env::consts::ARCH,
            "incompatible image"
        );
        ensure!(
            self.helper.is_absolute() && self.helper.is_file() && !self.helper.is_symlink(),
            "isolated VM helper is missing"
        );
        for (name, expected) in [
            ("kernel", Some(image.kernel_sha256)),
            ("initramfs.gz", Some(image.initrd_sha256)),
            ("tools.ext4", image.tools_sha256),
        ] {
            let path = self.image.join(name);
            if let Some(expected) = expected {
                ensure!(
                    kithrail_core::valid_hash(&expected) && path.is_file() && !path.is_symlink(),
                    "invalid guest component {name}"
                );
                if verify {
                    ensure!(
                        hash_path(&path)? == expected,
                        "guest integrity failure for {name}"
                    );
                }
            } else {
                ensure!(
                    !path.try_exists()? && !path.is_symlink(),
                    "unverified toolchain"
                );
            }
        }
        Ok(())
    }
    pub fn check(&self) -> Result<()> {
        self.check_image(true)?;
        ensure!(
            self.scratch.is_absolute() && self.scratch.is_dir() && !self.scratch.is_symlink(),
            "scratch directory unavailable"
        );
        ensure!(
            free_mib(&self.scratch)?
                >= u64::from(self.limits.disk_mib) + u64::from(self.limits.min_free_mib),
            "insufficient free disk"
        );
        Ok(())
    }
    /// Lightweight inventory for scheduling and display. Boot separately
    /// verifies all payloads, including the tool disk, against the manifest.
    pub fn inventory(&self) -> kithrail_core::Map<String> {
        let Some(image) = std::fs::read(self.image.join("image.json"))
            .ok()
            .and_then(|data| serde_json::from_slice::<Manifest>(&data).ok())
        else {
            return Default::default();
        };
        if image.version == 1
            && image.arch == std::env::consts::ARCH
            && image.tools_sha256.is_some()
            && self.image.join("tools.ext4").is_file()
        {
            image.toolchains
        } else {
            Default::default()
        }
    }
}

pub struct Session {
    proc: Child,
    // Child::wait closes the child's stdin. Own the pipe independently so a
    // cancelled wait cannot interrupt the next authenticated broker request.
    input: ChildStdin,
    key: [u8; 32],
    seq: u64,
    deadline: Instant,
    transfers: TransferMeter,
    cancel: CancellationToken,
    layered: bool,
    source: Option<source::Source>,
    inspected: bool,
    protection: Option<String>,
    _guard: std::fs::File,
    _volume: TempDir,
}
impl Session {
    pub async fn boot(cfg: &Config, cancel: CancellationToken) -> Result<Self> {
        Self::launch(cfg, cancel, false).await
    }
    pub async fn for_tree(
        cfg: &Config,
        cancel: CancellationToken,
        tree: &kithrail_project::Tree,
    ) -> Result<Self> {
        let large = (tree.files.len() >= 512 || tree.total >= 8 * 1048576)
            && tree.files.len() <= kithrail_protocol::SOURCE_FILES;
        let manifest =
            serde_json::from_slice::<Manifest>(&std::fs::read(cfg.image.join("image.json"))?)?;
        ensure!(
            tree.spec.protected_paths.is_empty() || manifest.protected_inputs == 1,
            "this guest cannot monitor protected inputs"
        );
        ensure!(
            !tree
                .spec
                .checks
                .iter()
                .any(|c| c.capture_after_stdout.is_some())
                || manifest.display_cue == 1,
            "this guest cannot wait for a scene before capture"
        );
        let capable = large && manifest.source_layer == 1;
        ensure!(
            capable
                || tree.total
                    <= u64::from(cfg.limits.transfer_mib.min(cfg.limits.disk_mib)) * 1048576,
            "selected inputs exceed the guest disk or transfer limit"
        );
        Self::launch(cfg, cancel, capable).await
    }
    async fn launch(cfg: &Config, cancel: CancellationToken, layered: bool) -> Result<Self> {
        let checked = cfg.clone();
        tokio::task::spawn_blocking(move || checked.check()).await??;
        let dir = tempfile::Builder::new()
            .prefix("kithrail-vm-")
            .tempdir_in(&cfg.scratch)?;
        let guard = lifecycle::guard(dir.path())?;
        let lim = &cfg.limits;
        let disk = dir.path().join("writable.raw");
        let toolchain = cfg.image.join("tools.ext4");
        let key = rand::random();
        let boot = Boot {
            source_layer: layered,
            kernel: cfg.image.join("kernel"),
            initrd: cfg.image.join("initramfs.gz"),
            tools: toolchain.exists().then_some(toolchain),
            disk: disk.clone(),
            memory_mib: lim.memory_mib,
            disk_mib: lim.disk_mib,
            cores: lim.cores,
            pids: lim.pids,
            seconds: lim.seconds,
            auth: key,
            diagnostics: cfg.diagnostics,
        };
        boot.check()?;
        #[cfg(target_os = "macos")]
        {
            let scratch = cfg.scratch.clone();
            let limits = lim.clone();
            tokio::task::spawn_blocking(move || lifecycle::reserve(&disk, &scratch, &limits))
                .await??;
        }
        ensure!(!cancel.is_cancelled(), "cancelled");
        let mut proc = Command::new(&cfg.helper)
            .env_clear()
            .current_dir(dir.path())
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if cfg.diagnostics {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .spawn()?;
        let mut input = proc.stdin.take().context("missing guest input")?;
        input
            .write_all(&frame(&serde_json::to_vec(&boot)?, 16384)?)
            .await?;
        let mut session = Self {
            inspected: false,
            protection: None,
            layered,
            source: None,
            proc,
            input,
            key,
            seq: 0,
            deadline: Instant::now() + Duration::from_secs(lim.seconds as u64),
            transfers: TransferMeter::new(lim.transfer_mib as u64 * 1048576),
            cancel,
            _guard: guard,
            _volume: dir,
        };
        let response = session
            .send(Request::Hello)
            .await
            .context("isolated guest handshake failed")?;
        ensure!(
            matches!(response,Reply::Hello{arch,os,uid:1000} if arch==std::env::consts::ARCH && os=="linux"),
            "unrecognized or privileged guest"
        );
        Ok(session)
    }
    /// Check before reserving allowance for a guest-dependent model turn.
    pub fn require_live(&mut self) -> Result<()> {
        ensure!(!self.cancel.is_cancelled(), "interrupted by node policy");
        ensure!(
            Instant::now() < self.deadline,
            "private guest time limit reached"
        );
        ensure!(self.proc.try_wait()?.is_none(), "private guest exited");
        Ok(())
    }

    /// Race a model request against the lifetime of its specific workspace.
    /// A dropped wait leaves the authenticated channel usable.
    pub async fn terminated(&mut self) -> anyhow::Error {
        match timeout_at(self.deadline, self.proc.wait()).await {
            Err(_) => anyhow::anyhow!("private guest time limit reached"),
            Ok(Ok(_)) => anyhow::anyhow!("private guest exited during generation"),
            Ok(Err(error)) => anyhow::Error::new(error).context("lost private guest"),
        }
    }

    async fn send(&mut self, req: Request) -> Result<Reply> {
        let cancel = self.cancel.clone();
        let result = tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(anyhow::anyhow!("interrupted by node policy")),
            r=timeout_at(self.deadline,async{
                let mut next=req;
                loop{
                    let frame=authenticated(&self.key,self.seq*2,&next)?;
                    self.input.write_all(&frame).await?;
                    let reader=self.proc.stdout.as_mut().context("VM stopped")?;
                    let len=reader.read_u32().await? as usize;
                    ensure!(len<=MAX_FRAME,"oversize VM reply");
                    let mut data=vec![0;len];reader.read_exact(&mut data).await?;
                    let reply=open::<Reply>(&self.key,self.seq*2+1,&data)?;
                    self.seq+=1;
                    if let Reply::Fetch{file,offset}=reply{
                        let source=self.source.as_mut().context("guest has no pinned sources")?;
                        next=source.fetch(file,offset,&mut self.transfers).await?;
                    }else{break Ok::<_,anyhow::Error>(reply)}
                }
            })=>r.context("workspace time limit reached").flatten(),
        };
        // An interrupted frame cannot be resumed safely. Stop the helper
        // immediately, even if the caller retains the session for cleanup.
        // A complete authenticated guest error below is still recoverable.
        let result = result.inspect_err(|_| {
            let _ = self.proc.start_kill();
        })?;
        if let Reply::Error { message } = result {
            bail!("guest: {message}")
        }
        Ok(result)
    }
    pub async fn seed(&mut self, path: &str, data: &[u8], executable: bool) -> Result<()> {
        ensure!(
            relative(path) && data.len() as u64 <= self.transfers.remaining(),
            "input path or allowance denied"
        );
        self.transfers.charge(data.len() as u64, None)?;
        for i in 0..data.len().div_ceil(CHUNK).max(1) {
            let offset = i * CHUNK;
            let data = b64(&data[offset..(offset + CHUNK).min(data.len())]);
            ensure!(
                matches!(
                    self.send(Request::Write {
                        path: path.into(),
                        offset: offset as u64,
                        data,
                        executable
                    })
                    .await?,
                    Reply::Ok
                ),
                "failed to stage file"
            );
        }
        Ok(())
    }
    pub async fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>> {
        ensure!(relative(path), "unsafe guest path");
        let mut out = vec![];
        loop {
            let Reply::File { data, size } = self
                .send(Request::Read {
                    path: path.into(),
                    offset: out.len() as u64,
                    limit: CHUNK,
                })
                .await?
            else {
                bail!("unexpected file response")
            };
            ensure!(
                size <= limit as u64 && size <= self.transfers.remaining(),
                "file exceeds quota"
            );
            let bytes = unb64(&data)?;
            out.extend_from_slice(&bytes);
            ensure!(out.len() as u64 <= size, "file changed during transfer");
            if out.len() as u64 == size {
                self.transfers.charge(size, None)?;
                return Ok(out);
            }
            ensure!(!bytes.is_empty(), "short file transfer");
        }
    }
    pub async fn remove(&mut self, path: &str) -> Result<()> {
        ensure!(relative(path), "unsafe path");
        ensure!(
            matches!(
                self.send(Request::Remove { path: path.into() }).await?,
                Reply::Ok
            ),
            "file removal failed"
        );
        Ok(())
    }
    pub async fn check(&mut self, spec: &ProjectSpec, check: &Check) -> Result<Reply> {
        ensure!(
            spec.checks.contains(check) && relative(&check.repo),
            "unapproved validation"
        );
        ensure!(
            self.protection == evidence::protection_scope(spec),
            "protected validation inputs were not prepared for this specification"
        );
        if check.visual {
            ensure!(
                spec.toolchains
                    .get("display")
                    .is_some_and(|v| v == "xvfb-software"),
                "a visual check requires a private graphical display"
            );
            self.send(Request::Visual {
                cwd: check.repo.clone(),
                argv: check.argv.clone(),
                capture_after_stdout: check.capture_after_stdout.clone(),
            })
            .await
        } else {
            self.send(Request::Check {
                cwd: check.repo.clone(),
                argv: check.argv.clone(),
            })
            .await
        }
    }
    pub async fn mcp(
        &mut self,
        spec: &ProjectSpec,
        repo: &str,
        tool: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Reply> {
        ensure!(
            repo == "game.shared"
                && studio::permitted(spec, tool)
                && spec
                    .toolchains
                    .get("display")
                    .is_some_and(|d| d == "xvfb-software")
                && spec
                    .toolchains
                    .get("godot")
                    .is_some_and(|d| d == "4.7.2-standard")
                && kithrail_protocol::studio_read(tool, &arguments),
            "unapproved Studio interaction"
        );
        if let Some(asset) = arguments.get("asset_id").and_then(|v| v.as_str()) {
            let source = spec
                .repos
                .iter()
                .find(|r| r.name == repo)
                .context("unknown source")?;
            let name = asset.strip_prefix("src/").unwrap_or(asset);
            ensure!(
                kithrail_project::allowed(source, &format!("src/{name}")),
                "asset is outside the assigned project"
            );
        }
        self.inspected = true;
        let Reply::Mcp { result } = self
            .send(Request::Mcp {
                name: tool.into(),
                arguments,
            })
            .await?
        else {
            bail!("expected Studio response")
        };
        let bytes = serde_json::to_vec(&result)?.len() as u64;
        ensure!(
            bytes <= self.transfers.remaining(),
            "no guest transfer allowance for this Studio response"
        );
        self.transfers.charge(bytes, None)?;
        Ok(Reply::Mcp { result })
    }
    pub async fn finish(mut self) -> Result<()> {
        self.send(Request::Finish).await?;
        drop(self.input);
        let status = tokio::time::timeout(Duration::from_secs(7), self.proc.wait()).await??;
        ensure!(status.success(), "VM cleanup did not finish normally");
        Ok(())
    }
}
