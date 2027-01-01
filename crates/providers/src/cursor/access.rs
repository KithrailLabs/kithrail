//! The SDK owns its browser handshake. A fresh private process passes one
//! purpose-bound, expiring API key to the node's OS credential store. The
//! owner receives only local status. This does not establish work authority.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

const PREFIX: &str = "kithrail-cursor/v1 ";
const MAX_KEY: usize = 4096;
const INTERRUPTED: &str = "Cursor sign-in did not finish. If you approved it in the browser, check the provider dashboard and revoke any unused Kithrail key.";

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CursorStatus {
    Missing,
    Manual,
    Browser { expires_at: u64, expired: bool },
}

fn slot(account: &str) -> Result<String> {
    ensure!(
        valid_name(account) && !matches!(account, "codex-included" | "claude-included"),
        "choose a nonsecret Cursor account alias"
    );
    Ok(format!("provider/cursor/{account}"))
}

// Manual keys have no spaces. Keep the expiry in the same OS record as
// the browser key so a backup or failed database write cannot detach it.
pub(super) struct Credential<'a> {
    key: &'a str,
    pub(super) expires_at: Option<u64>,
}
impl<'a> Credential<'a> {
    pub(super) fn parse(secret: &'a str) -> Result<Self> {
        let (expires_at, key) = if let Some(record) = secret.strip_prefix(PREFIX) {
            let (stamp, key) = record
                .split_once(' ')
                .context("invalid saved Cursor sign-in")?;
            let expires = stamp
                .parse::<u64>()
                .context("invalid Cursor sign-in expiry")?;
            ensure!(
                expires.to_string() == stamp && expires <= 253_402_300_799 && valid_key(key),
                "invalid browser credential"
            );
            (Some(expires), key)
        } else {
            ensure!(
                (1..=65_536).contains(&secret.len())
                    && secret.bytes().all(|b| b.is_ascii_graphic()),
                "invalid saved Cursor key"
            );
            (None, secret)
        };
        Ok(Self { key, expires_at })
    }

    fn status(&self, at: u64) -> CursorStatus {
        match self.expires_at {
            Some(expires_at) => CursorStatus::Browser {
                expires_at,
                expired: at >= expires_at,
            },
            None => CursorStatus::Manual,
        }
    }

    pub(super) fn usable(&self, at: u64, payment: Option<&Payment>) -> Result<&str> {
        if let Some(end) = self.expires_at {
            ensure!(
                at < end,
                "the Cursor browser key expired. Withdraw the account and sign in again"
            );
            if let Some(terms) = payment {
                ensure!(
                    matches!(terms,Payment::Included{expires,..} if *expires<=end),
                    "a Cursor browser key permits included work only, within its login lifetime"
                );
            }
        }
        Ok(self.key)
    }
}

fn valid_key(key: &str) -> bool {
    (1..=MAX_KEY).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
}

fn status(secret: Option<&str>, at: u64) -> Result<CursorStatus> {
    secret.map_or(Ok(CursorStatus::Missing), |s| {
        Ok(Credential::parse(s)?.status(at))
    })
}

pub fn cursor_status(account: &str) -> Result<CursorStatus> {
    let secret = kithrail_identity::vault_optional(&slot(account)?)?;
    status(secret.as_ref().map(|s| s.as_str()), now())
}

fn forget(status: CursorStatus, expected: u64, remove: impl FnOnce() -> Result<()>) -> Result<()> {
    ensure!(
        matches!(status, CursorStatus::Browser{expires_at,..} if expires_at == expected),
        "check the current browser sign-in before forgetting it"
    );
    remove()
}

/// Local-only removal. The provider retains the key until expiry or remote
/// revocation by the account owner. Never replace or remove a manually saved key.
pub fn forget_cursor_login(account: &str, expected: u64) -> Result<()> {
    let alias = slot(account)?;
    forget(cursor_status(account)?, expected, || {
        kithrail_identity::vault_delete(&alias)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Address<'a> {
    version: u8,
    url: &'a str,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt<'a> {
    version: u8,
    key: &'a str,
    expires_at: u64,
}

fn address(frame: &[u8]) -> Result<&str> {
    let first: Address = serde_json::from_slice(frame).map_err(|_| anyhow::anyhow!(INTERRUPTED))?;
    // The pinned SDK opens exactly this URL with these parameters. Reject
    // redirects, extra query keys, malformed challenges and arbitrary URLs.
    let (challenge, uuid) = first
        .url
        .strip_prefix("https://cursor.com/loginDeepControl?challenge=")
        .and_then(|s| s.strip_suffix("&mode=login&redirectTarget=sdk"))
        .and_then(|s| s.split_once("&uuid="))
        .context("unexpected Cursor login URL")?;
    ensure!(
        first.version == 1
            && challenge.len() == 43
            && URL_SAFE_NO_PAD
                .decode(challenge)
                .is_ok_and(|b| b.len() == 32)
            && uuid.len() == 36
            && uuid.as_bytes()[14] == b'4'
            && matches!(uuid.as_bytes()[19], b'8' | b'9' | b'a' | b'b')
            && uuid
                .bytes()
                .enumerate()
                .all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }),
        "unexpected Cursor sign-in request"
    );
    Ok(first.url)
}

fn credential(frame: &[u8], days: u16, at: u64) -> Result<(Zeroizing<String>, u64)> {
    let r: Receipt = serde_json::from_slice(frame).map_err(|_| anyhow::anyhow!(INTERRUPTED))?;
    ensure!(
        r.version == 1
            && valid_key(r.key)
            && matches!(days, 30 | 90 | 365)
            && r.expires_at > at.saturating_add(60)
            && r.expires_at <= at.saturating_add(u64::from(days) * 86_400),
        INTERRUPTED
    );
    Ok((
        Zeroizing::new(format!("{PREFIX}{} {}", r.expires_at, r.key)),
        r.expires_at,
    ))
}

async fn read_frame(
    reader: &mut (impl tokio::io::AsyncRead + Unpin),
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>> {
    // The two frames are strictly sequential. A valid success cannot exist
    // before the browser has completed. Avoid deserializing secrets as Value
    // or retaining an unbounded copy on malformed input.
    let mut bytes = Zeroizing::new(vec![0u8; limit]);
    let mut used = 0;
    loop {
        ensure!(used < limit, INTERRUPTED);
        let n = reader.read(&mut bytes[used..]).await.context(INTERRUPTED)?;
        ensure!(n > 0, INTERRUPTED);
        used += n;
        if let Some(line) = bytes[..used].iter().position(|&b| b == b'\n') {
            ensure!(line + 1 == used, INTERRUPTED);
            bytes.truncate(line);
            return Ok(bytes);
        }
    }
}

async fn open_browser(url: &str) -> Result<()> {
    let program = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "/usr/bin/xdg-open"
    };
    let mut cmd = Command::new(program);
    cmd.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    ensure!(
        timeout(Duration::from_secs(15), cmd.status())
            .await??
            .success(),
        "could not open the Cursor sign-in page"
    );
    Ok(())
}

pub(super) async fn probe_login(node: &Path, adapter: &Path, dir: &Path) -> Result<()> {
    let mut child = start(node, adapter, dir, true)?
        .arg("--probe-login")
        .stdin(Stdio::null())
        .spawn()?;
    let mut frame = vec![];
    child
        .stdout
        .take()
        .context("missing Cursor adapter output")?
        .take(513)
        .read_to_end(&mut frame)
        .await?;
    ensure!(
        frame.len() <= 512
            && child.wait().await?.success()
            && serde_json::from_slice::<Value>(&frame).ok()
                == Some(json!({"version":1,"login":"browser","store":false})),
        "update the pinned Cursor adapter for private browser sign-in"
    );
    Ok(())
}

async fn receive(
    node: &Path,
    adapter: &Path,
    days: u16,
    cancel: &CancellationToken,
) -> Result<(Zeroizing<String>, u64)> {
    let dir = tempfile::tempdir()?;
    timeout(
        Duration::from_secs(8),
        probe_login(node, adapter, dir.path()),
    )
    .await
    .context("Cursor login availability check timed out")??;
    ensure!(!cancel.is_cancelled(), "Cursor sign-in cancelled");
    let mut process = start(node, adapter, dir.path(), false)?
        .arg("--browser-login")
        .spawn()?;
    send(
        &mut process,
        &json!({"version":1,"operation":"browser_login","days":days}),
    )
    .await?;
    let mut reader = process
        .stdout
        .take()
        .context("missing Cursor login reply")?;
    let _run = ActiveRun(Some((process, dir)));
    let initial = read_frame(&mut reader, 1024).await?;
    ensure!(!cancel.is_cancelled(), "Cursor sign-in cancelled");
    open_browser(address(&initial)?).await?;
    let reply = read_frame(&mut reader, MAX_KEY + 512).await?;
    credential(&reply, days, now())
}

fn save(
    secret: &str,
    expires_at: u64,
    approve: impl FnOnce() -> Result<()>,
    persist: impl FnOnce(&str) -> Result<()>,
) -> Result<CursorStatus> {
    approve().context(INTERRUPTED)?;
    persist(secret).context(INTERRUPTED)?;
    Ok(CursorStatus::Browser {
        expires_at,
        expired: false,
    })
}

fn slot_matches(saved: Option<&str>, previous: Option<u64>) -> Result<()> {
    let active = status(saved, now())?;
    let valid = match (active, previous) {
        (CursorStatus::Missing, None) => true,
        (CursorStatus::Browser { expires_at, .. }, Some(expected)) => expires_at == expected,
        _ => false,
    };
    ensure!(
        valid,
        "the saved key changed. Check the local Cursor login first"
    );
    Ok(())
}

fn renewed(frame: &Value, owner: &LoginCheck, previous: Option<u64>, expiry: u64) -> Result<()> {
    ensure!(
        previous.is_none_or(|p| expiry > p),
        "a renewed key must extend the login"
    );
    verify_owner(frame, Some(owner), true)?;
    Ok(())
}

/// Only the owner can invoke this after accepting the SDK key lifetime.
/// A renewal must match a previously enrolled SDK user. A successful login
/// alone never changes project, model or spending authority.
pub async fn cursor_login(
    adapter: &Path,
    account: &str,
    days: u16,
    previous: Option<u64>,
    owner: &LoginCheck,
    cancel: &CancellationToken,
    approve: impl Fn() -> Result<()> + Send + Sync,
) -> Result<CursorStatus> {
    ensure!(
        matches!(days, 30 | 90 | 365),
        "choose a 30, 90 or 365 day key"
    );
    let alias = slot(account)?;
    approve()?;
    let initial = kithrail_identity::vault_optional(&alias)?;
    slot_matches(initial.as_ref().map(|v| v.as_str()), previous)?;
    let Endpoint::Cursor { node, adapter } = Endpoint::cursor(adapter).await? else {
        unreachable!()
    };
    approve()?;
    let (secret, expires_at) = tokio::select! {
        biased;
        _=cancel.cancelled()=>bail!(INTERRUPTED),
        reply=timeout(Duration::from_secs(300),receive(&node,&adapter,days,cancel))=>
            reply.context(INTERRUPTED)??,
    };
    let credential = Credential::parse(&secret)?;
    let frame = tokio::select! {
        biased;
        _=cancel.cancelled()=>bail!(INTERRUPTED),
        reply=timeout(Duration::from_secs(30),read_account(&node,&adapter,credential.usable(now(),None)?,"identity"))=>
          reply.context(INTERRUPTED)?.context(INTERRUPTED)?,
    };
    renewed(&frame, owner, previous, expires_at).context(INTERRUPTED)?;
    save(
        &secret,
        expires_at,
        || {
            approve()?;
            ensure!(!cancel.is_cancelled() && now() < expires_at, INTERRUPTED);
            Ok(())
        },
        |value| {
            if let Some(before) = initial {
                ensure!(
                    kithrail_identity::vault_get(&alias)?.as_str() == before.as_str(),
                    INTERRUPTED
                );
                ensure!(!cancel.is_cancelled(), INTERRUPTED);
                kithrail_identity::vault_set(&alias, value)
            } else {
                kithrail_identity::vault_create(&alias, value)
            }
        },
    )
}
