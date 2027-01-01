//! Owner-operated Claude Code. Only the official CLI handles the sign-in
//! link, callback and credentials. The personal session never exposes a
//! token, runs native tools or supplies a key to the Messages API.
#[cfg(unix)]
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
#[cfg(unix)]
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
#[cfg(unix)]
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
#[cfg(unix)]
use tokio::{io::AsyncReadExt, process::Command, time::timeout};
#[cfg(unix)]
use tokio_util::sync::CancellationToken;

mod limits;
pub use limits::{LimitScope, LimitState, RateSignal};
#[cfg(unix)]
mod personal;
#[cfg(all(test, unix))]
mod tests;
#[cfg(unix)]
pub use personal::{Personal, RateObserver, Reply};

#[cfg(unix)]
/// Never let a new login inherit a previous subscriber's grant. Run this
/// check with the same private profile lock used for turns and discovery.
async fn check_account_change(home: &Path) -> Result<()> {
    if !home.join("organization.sqlite").try_exists()? {
        return Ok(());
    }
    let home = home.to_owned();
    let account = tokio::task::spawn_blocking(move || {
        kithrail_protocol::rpc(
            &home,
            &serde_json::json!({"op":"account","account":"claude-included"}),
        )
    })
    .await?
    .context("Start the Kithrail node to check existing Claude Code assignments")?;
    allow_change(&account)
}

#[cfg(unix)]
fn allow_change(account: &serde_json::Value) -> Result<()> {
    ensure!(
        account["account"] == "claude-included"
            && account
                .get("authorization")
                .is_some_and(serde_json::Value::is_null)
            && account["models"].as_array().is_some_and(Vec::is_empty)
            && account["in_flight"].as_array().is_some_and(Vec::is_empty)
            && account["allowance"]["outstanding"]
                .as_object()
                .is_some_and(|v| v.is_empty()),
        "Withdraw Claude Code access and reconcile pending requests before changing accounts"
    );
    Ok(())
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Status,
    Login,
    Logout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Plan {
    Pro,
    Max,
    Ultra,
    Team,
    Enterprise,
}

/// The entire public response. In particular, never forward CLI JSON, an
/// account identifier, an email address or raw CLI diagnostics to a webview.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Missing,
    SignedOut,
    Connected { plan: Plan, expires_at: Option<i64> },
    Unverified,
    Expired,
    StorageWarning,
}

#[cfg(windows)]
#[derive(Default)]
pub struct Auth;
#[cfg(windows)]
impl Auth {
    pub fn cancel(&self) {}
    pub async fn run(&self, _: &std::path::Path, _: Action) -> anyhow::Result<Status> {
        anyhow::bail!(
            "Claude Code requires a verified private installation on a macOS or Linux peer"
        )
    }
}

#[cfg(unix)]
fn installed() -> Option<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        paths.push(home.join(".local/bin/claude"));
        #[cfg(target_os = "macos")]
        paths.push(home.join("Library/Application Support/Claude/claude-code-fixed/a/claude.app/Contents/MacOS/claude"));
    }
    paths.extend(
        [
            "/opt/homebrew/bin/claude",
            "/usr/local/bin/claude",
            "/usr/bin/claude",
        ]
        .map(PathBuf::from),
    );
    paths
        .into_iter()
        .filter_map(|p| p.canonicalize().ok())
        .find(|path| {
            path.metadata().is_ok_and(|m| {
                m.is_file()
                    && m.mode() & 0o111 != 0
                    && m.mode() & 0o022 == 0
                    && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() })
            })
        })
}

#[cfg(target_os = "macos")]
async fn verify(exe: &Path) -> Result<()> {
    let mut cmd = Command::new("/usr/bin/codesign");
    cmd.env_clear()
        .args([
            "--verify",
            "--strict",
            "-R=anchor apple generic and certificate leaf[subject.OU] = \"Q6L2SF6YDW\"",
        ])
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    ensure!(
        timeout(Duration::from_secs(20), cmd.status())
            .await??
            .success(),
        "Unable to verify Anthropic’s Claude Code signature. Reinstall the official client."
    );
    Ok(())
}

#[cfg(unix)]
fn private_dir(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        path.is_absolute()
            && meta.is_dir()
            && meta.uid() == unsafe { libc::geteuid() }
            && meta.mode() & 0o077 == 0,
        "Claude Code requires a private, owner-only Kithrail profile"
    );
    Ok(())
}

/// Only deserialize values needed to validate this specific login. Ignore
/// personal fields even when the CLI reports them on a failed sign-in.
#[cfg(unix)]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    logged_in: bool,
    auth_method: String,
    api_provider: String,
    config_directory: PathBuf,
    subscription_type: Option<String>,
    login_expires_at: Option<serde_json::Value>,
    api_key_source: Option<String>,
}

#[cfg(unix)]
fn decode(data: &[u8], code: Option<i32>, profile: &Path) -> Result<Status> {
    let report: Report = serde_json::from_slice(data).map_err(|_| {
        anyhow::anyhow!("Claude Code returned an unsupported status. Update the official client.")
    })?;
    ensure!(
        report.config_directory == profile,
        "Claude Code did not use its dedicated Kithrail profile"
    );
    if !report.logged_in && code == Some(1) && report.auth_method == "none" {
        return Ok(Status::SignedOut);
    }
    ensure!(
        report.logged_in && code == Some(0),
        "Claude Code could not confirm sign-in"
    );
    if report.auth_method != "claude.ai"
        || report.api_provider != "firstParty"
        || report.api_key_source.is_some()
    {
        return Ok(Status::Unverified);
    }
    let plan = match report.subscription_type.as_deref() {
        Some("pro") => Plan::Pro,
        Some("max") => Plan::Max,
        Some("ultra") => Plan::Ultra,
        Some("team") => Plan::Team,
        Some("enterprise") => Plan::Enterprise,
        _ => return Ok(Status::Unverified),
    };
    let expires_at = match report.login_expires_at {
        None => None,
        Some(value) => {
            let at = match value {
                serde_json::Value::String(date) => OffsetDateTime::parse(&date, &Rfc3339)
                    .ok()
                    .map(|t| t.unix_timestamp()),
                serde_json::Value::Number(number) => number
                    .as_i64()
                    .map(|n| if n >= 1_000_000_000_000 { n / 1000 } else { n }),
                _ => None,
            };
            let Some(at) = at else {
                return Ok(Status::Unverified);
            };
            if at <= OffsetDateTime::now_utc().unix_timestamp() {
                return Ok(Status::Expired);
            }
            Some(at)
        }
    };
    Ok(Status::Connected { plan, expires_at })
}

#[cfg(unix)]
pub type LoginCheck<'a> = &'a (dyn Fn(Option<&str>) -> Result<()> + Send + Sync);

#[cfg(unix)]
struct Session {
    cli: PathBuf,
    profile: PathBuf,
    scratch: tempfile::TempDir,
    _lock: File,
}

// The official client creates a passive counter after its first turn, even
// in safe mode. Accept only that cache, never installed plugins or links.
#[cfg(unix)]
fn check_builtin_store(plugins: &Path) -> Result<()> {
    private_dir(plugins)?;
    for item in fs::read_dir(plugins)? {
        let folder = item?;
        ensure!(
            folder.file_name() == "store",
            "custom Claude Code plugins are disabled"
        );
        private_dir(&folder.path())?;
        for item in fs::read_dir(folder.path())? {
            let file = item?;
            let name = file.file_name();
            let hash = name
                .to_str()
                .and_then(|s| s.strip_prefix("cc-plugin-agents-md_builtin-"))
                .and_then(|s| s.strip_suffix(".json"));
            let meta = file.path().symlink_metadata()?;
            ensure!(
                hash.is_some_and(|h| h.len() == 12 && h.bytes().all(|c| c.is_ascii_hexdigit()))
                    && meta.is_file()
                    && meta.nlink() == 1
                    && meta.mode() & 0o077 == 0
                    && meta.uid() == unsafe { libc::geteuid() }
                    && meta.len() <= 16384,
                "unrecognized Claude Code plugin cache"
            );
            let data: serde_json::Value = serde_json::from_slice(&fs::read(file.path())?)?;
            ensure!(
                data.as_object()
                    .is_some_and(|m| m.len() == 1 && data["usage-rows-queued"].is_string()),
                "unexpected Claude Code plugin settings"
            );
        }
    }
    Ok(())
}

#[cfg(unix)]
impl Session {
    fn open(home: &Path, cli: PathBuf) -> Result<Self> {
        private_dir(home)?;
        let profile = home.canonicalize()?.join("claude-code-login");
        match fs::DirBuilder::new().mode(0o700).create(&profile) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        private_dir(&profile)?;
        // Serialize the desktop and terminal even with no daemon running.
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(profile.join("kithrail-auth.lock"))?;
        ensure!(
            lock.metadata()?.is_file(),
            "invalid Claude Code sign-in lock"
        );
        lock.try_lock()
            .context("Claude Code account check or sign-in already in progress")?;
        for entry in fs::read_dir(&profile)? {
            let item = entry?;
            let name = item.file_name();
            let m = item.path().symlink_metadata()?;
            ensure!(
                !m.is_symlink()
                    && m.uid() == unsafe { libc::geteuid() }
                    && !matches!(
                        name.to_str(),
                        Some("settings.json" | "settings.local.json" | ".mcp.json" | "hooks")
                    ),
                "remove custom settings or links from the dedicated Claude Code profile"
            );
            if name == "plugins" {
                check_builtin_store(&item.path())?;
            }
            if name == ".credentials.json" {
                ensure!(
                    m.is_file() && m.mode() & 0o077 == 0,
                    "Claude Code credential storage must be private"
                );
            }
        }
        Ok(Self {
            cli,
            profile,
            scratch: tempfile::tempdir()?,
            _lock: lock,
        })
    }

    fn client(&self) -> Command {
        let mut cmd = Command::new(&self.cli);
        // Claude Code must retain its real OS user for the Keychain and
        // browser. Never inherit API keys, OAuth overrides, proxies, custom
        // endpoints, project settings, credential helpers or BROWSER.
        cmd.env_clear()
            .current_dir(self.scratch.path())
            .env("CLAUDE_CONFIG_DIR", &self.profile)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("TMPDIR", self.scratch.path())
            .env("DISABLE_AUTOUPDATER", "1")
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for key in [
            "HOME",
            "USER",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XAUTHORITY",
            "DBUS_SESSION_BUS_ADDRESS",
            "XDG_RUNTIME_DIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd
    }

    fn command(&self) -> Command {
        let mut cmd = self.client();
        cmd.arg("auth");
        cmd
    }

    async fn status(&self) -> Result<Status> {
        self.status_checked(None).await
    }

    async fn status_checked(&self, check: Option<LoginCheck<'_>>) -> Result<Status> {
        const MAX: u64 = 32 * 1024;
        let mut proc = self
            .command()
            .args(["status", "--json"])
            .stdout(Stdio::piped())
            .spawn()
            .context("could not start Claude Code")?;
        let mut data = Vec::new();
        proc.stdout
            .take()
            .context("missing Claude Code status")?
            .take(MAX + 1)
            .read_to_end(&mut data)
            .await?;
        ensure!(
            data.len() <= MAX as usize,
            "Claude Code status exceeded its size limit"
        );
        let result = decode(&data, proc.wait().await?.code(), &self.profile)?;
        if cfg!(target_os = "macos")
            && matches!(result, Status::Connected { .. })
            && self.profile.join(".credentials.json").try_exists()?
        {
            return Ok(Status::StorageWarning);
        }
        if matches!(result, Status::Connected { .. })
            && let Some(verify) = check
        {
            // Borrow an optional public login label only long enough to
            // compare it on this device. It is never a credential or an ID.
            #[derive(Deserialize)]
            struct Label<'a> {
                #[serde(borrow)]
                email: Option<std::borrow::Cow<'a, str>>,
            }
            let label: Label<'_> = serde_json::from_slice(&data)
                .map_err(|_| anyhow::anyhow!("Claude Code returned an invalid account label"))?;
            verify(label.email.as_deref())?;
        }
        Ok(result)
    }

    async fn perform(&self, action: Action) -> Result<Status> {
        let before = timeout(Duration::from_secs(25), self.status())
            .await
            .context("Checking Claude Code sign-in timed out")??;
        let mut cmd = self.command();
        match action {
            Action::Status => return Ok(before),
            Action::Login => {
                if matches!(before, Status::Connected { .. }) {
                    return Ok(before);
                }
                ensure!(
                    matches!(before, Status::SignedOut | Status::Expired),
                    "Sign out of the existing Kithrail Claude Code profile first"
                );
                cmd.args(["login", "--claudeai"]);
            }
            Action::Logout => {
                if before == Status::SignedOut {
                    return Ok(before);
                }
                cmd.arg("logout");
            }
        }
        // The CLI opens the browser and handles its loopback callback. Do
        // not capture OAuth URLs, accept codes, or relay arbitrary output.
        let done = cmd
            .status()
            .await
            .context("could not start Claude Code authentication")?;
        let after = timeout(Duration::from_secs(25), self.status())
            .await
            .context("Recheck your Claude Code connection")??;
        match action {
            Action::Login => ensure!(
                done.success() && after != Status::SignedOut,
                "Claude Code sign-in did not finish. Check the browser on this computer and try again."
            ),
            Action::Logout => ensure!(
                done.success() && after == Status::SignedOut,
                "Claude Code could not confirm sign-out. Check the connection again."
            ),
            Action::Status => unreachable!(),
        }
        Ok(after)
    }
}

#[cfg(unix)]
#[derive(Default)]
pub struct Auth {
    pending: Mutex<Option<CancellationToken>>,
}

#[cfg(unix)]
struct Pending<'a>(&'a Auth);
#[cfg(unix)]
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap().take();
    }
}

#[cfg(unix)]
impl Auth {
    pub fn cancel(&self) {
        if let Some(cancel) = self.pending.lock().unwrap().as_ref() {
            cancel.cancel();
        }
    }

    pub async fn run(&self, home: &Path, action: Action) -> Result<Status> {
        self.run_with(home, action, async {
            let Some(cli) = installed() else {
                return Ok(None);
            };
            #[cfg(target_os = "macos")]
            verify(&cli).await?;
            Ok(Some(cli))
        })
        .await
    }

    async fn run_with(
        &self,
        home: &Path,
        action: Action,
        find: impl Future<Output = Result<Option<PathBuf>>>,
    ) -> Result<Status> {
        let token = CancellationToken::new();
        let _guard = if action == Action::Login {
            let mut pending = self.pending.lock().unwrap();
            ensure!(
                pending.is_none(),
                "a Claude Code sign-in is already pending"
            );
            *pending = Some(token.clone());
            Some(Pending(self))
        } else {
            None
        };
        let work = async {
            let Some(cli) = find.await? else {
                return Ok(Status::Missing);
            };
            if action != Action::Login && !home.join("claude-code-login").try_exists()? {
                return Ok(Status::SignedOut);
            }
            let session = Session::open(home, cli)?;
            if action != Action::Status {
                check_account_change(home).await?;
            }
            session.perform(action).await
        };
        let seconds = if action == Action::Login { 600 } else { 70 };
        tokio::select! {
            biased;
            _ = token.cancelled() => bail!("Claude Code sign-in cancelled. Check the connection before retrying."),
            result = timeout(Duration::from_secs(seconds), work) =>
                result.context("Claude Code authentication timed out. Check the connection before retrying.")?,
        }
    }
}
