//! Shared owner-only permit exchange. No network or project material
//! travels over the inbox. Both the CLI and daemon use these exact rules.
use super::{Permit as FarmPermit, Request as FarmRequest};
use anyhow::{Context, Result, ensure};
use kithrail_identity::Signed;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::Path,
};

/// The entire public packet supplied to a private scheduler. Requiring the
/// full shape also prevents clobbering a different local health report.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Health {
    pub sampled_at: u64,
    pub enabled: bool,
    pub cpu_pct: u8,
    pub gpu_pct: Option<u8>,
    pub free_mib: u64,
    pub idle_secs: Option<u64>,
    pub on_ac: Option<bool>,
    pub hot: bool,
    pub memory_pressure: bool,
    pub thermal_pending: bool,
    /// Explicit Linux owner consent. Missing telemetry remains unknown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub headless: bool,
}

pub(super) fn require_health(path: &Path) -> Result<()> {
    let bytes = read_private(path)?;
    let prior: Health = serde_json::from_slice(&bytes)?;
    ensure!(
        serde_json::to_value(prior)? == serde_json::from_slice::<Value>(&bytes)?,
        "unexpected health file"
    );
    Ok(())
}

pub(super) fn read_private(path: &Path) -> Result<Vec<u8>> {
    private_input(path, 4096)
}

pub fn private_input(path: &Path, limit: usize) -> Result<Vec<u8>> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file()
                && meta.uid() == unsafe { libc::geteuid() }
                && meta.mode() & 0o077 == 0
                && meta.nlink() == 1,
            "expected a private regular file"
        );
        file
    };
    #[cfg(windows)]
    let file = kithrail_windows::read_private(path)?;
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "oversized private input");
    Ok(data)
}
pub fn read_permit(path: &Path) -> Result<Signed<FarmPermit>> {
    serde_json::from_slice(&read_private(path)?).map_err(|_| anyhow::anyhow!("invalid permit file"))
}

pub(super) fn directory(dir: &Path) -> Result<()> {
    let meta = dir.symlink_metadata()?;
    ensure!(
        dir.is_absolute() && meta.is_dir(),
        "use an absolute path to a private scheduler inbox"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
            "the scheduler inbox must be accessible only to its owner"
        );
    }
    #[cfg(windows)]
    kithrail_windows::check_private(dir, true)?;
    Ok(())
}

pub(super) fn broadcast(dir: &Path, health: Value) -> Result<()> {
    let dest = dir.join("health.json");
    if let Ok(meta) = dest.symlink_metadata() {
        ensure!(
            meta.is_file() && !meta.is_symlink(),
            "unsafe scheduler health file"
        );
        // Do not replace unrelated files even in the chosen inbox.
        require_health(&dest)?;
    }
    #[cfg(windows)]
    let mut tmp = tempfile::Builder::new().make_in(dir, kithrail_windows::create_file)?;
    #[cfg(unix)]
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(tmp.as_file_mut(), &health)?;
    tmp.flush()?;
    tmp.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

/// A manual watch may share a directory with unrelated owner files. Never
/// accept a lease past a damaged cancellation even in that mode.
pub fn poll(dir: &Path, call: &mut impl FnMut(FarmRequest) -> Result<Value>) -> Result<Value> {
    scan(dir, false, call)
}

/// A supervised folder belongs to one reviewed grant. Stop the session
/// if a control message cannot be safely processed. The daemon also
/// cancels outstanding leases on this path, retaining payment conditions.
pub(super) fn supervised(
    dir: &Path,
    call: &mut impl FnMut(FarmRequest) -> Result<Value>,
) -> Result<Value> {
    scan(dir, true, call)
}

fn scan(
    dir: &Path,
    supervised: bool,
    call: &mut impl FnMut(FarmRequest) -> Result<Value>,
) -> Result<Value> {
    directory(dir)?;
    broadcast(dir, call(FarmRequest::Health)?)?;
    let mut pending = vec![];
    let mut invalid_stops = BTreeSet::new();
    for (i, entry) in fs::read_dir(dir)?.enumerate() {
        ensure!(i < 4096, "too many files in scheduler inbox");
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let (nonce, submit) = if let Some(n) = name.strip_suffix(".stop") {
            (n, false)
        } else if let Some(n) = name.strip_suffix(".lease.json") {
            (n, true)
        } else {
            continue;
        };
        if !kithrail_core::valid_hash(nonce) {
            continue;
        }
        if !entry.file_type()?.is_file() {
            ensure!(!supervised, "unexpected scheduler message type");
            if !submit {
                invalid_stops.insert(nonce.to_owned());
            }
            continue;
        }
        ensure!(
            pending.len() < 2048,
            "inbox is full. Inspect pending private scheduler requests"
        );
        pending.push((submit, nonce.to_owned(), entry.path()));
    }
    // A valid stop always arrives at the durable ledger before any leases,
    // independent of the order in which the filesystem returned them.
    pending.sort();
    let mut accepted = 0;
    let mut rejected = 0;
    let mut stopped = 0;
    for (submit, id, path) in pending {
        let request = if submit {
            if invalid_stops.contains(&id) {
                rejected += 1;
                continue;
            }
            let Ok(permit) = read_permit(&path) else {
                ensure!(!supervised, "unreadable scheduler lease");
                rejected += 1;
                continue;
            };
            if permit.value.nonce() != id {
                ensure!(!supervised, "inconsistent scheduler lease");
                rejected += 1;
                continue;
            }
            FarmRequest::Submit {
                permit: Box::new(permit),
            }
        } else {
            if !read_private(&path).is_ok_and(|data| data.is_empty()) {
                ensure!(!supervised, "unreadable scheduler stop");
                invalid_stops.insert(id);
                rejected += 1;
                continue;
            }
            FarmRequest::Stop { id }
        };
        match call(request) {
            Ok(_) => {
                if submit {
                    accepted += 1;
                } else {
                    stopped += 1;
                }
                // The durable nonce ledger makes replay safe after a crash.
                fs::remove_file(path)?;
            }
            Err(_) => {
                // Do not lose a stop when the daemon is unavailable. If it
                // is still responsive, quarantine a rejected permit locally.
                call(FarmRequest::Health).context("scheduler daemon unavailable")?;
                rejected += 1;
                if !submit {
                    ensure!(!supervised, "scheduler stop was not confirmed");
                    break;
                }
                let rejected_name = path.with_extension("rejected");
                match rejected_name.symlink_metadata() {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        fs::rename(&path, &rejected_name)?;
                    }
                    Err(error) => return Err(error.into()),
                    Ok(_) => ensure!(!supervised, "repeated rejected permit"),
                }
            }
        }
    }
    Ok(json!({"accepted":accepted,"stopped":stopped,"rejected":rejected}))
}
