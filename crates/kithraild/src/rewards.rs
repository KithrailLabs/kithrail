//! File-based pairing and scoped private registration. The CLI only accepts
//! typed wallet responses and observer statements. It never forwards arbitrary file contents.
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use kithrail_protocol::rpc;
use kithrail_runtime::{RewardRequest, SignedStatement, WorkHandoff};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{BufRead, IsTerminal, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Subcommand)]
pub(super) enum Action {
    /// Show the device's local decision, pairing and grant count. Never contacts a chain.
    Status,
    /// Opt in to private KITH rewards. Activates no agent until paired and registered.
    Enable,
    /// Stop earning and forget this device's active grants and wallet association.
    Disable,
    /// Unpair this device and cancel any pending challenge, keeping the opt-in decision.
    Revoke,
    /// Create a device-signed, ten-minute challenge for a public testnet address.
    Challenge {
        #[arg(long)]
        chain_id: u64,
        #[arg(long)]
        address: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Pair a deployed contract account using a separately confirmed local verifier pin.
    ContractChallenge {
        #[arg(long)]
        profile: PathBuf,
        #[arg(long)]
        expected: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Verify the signed response from the owner's trusted local wallet.
    Pair {
        #[arg(long)]
        response: PathBuf,
    },
    /// Verify a signed statement. Compare the initial --source with the trusted light client.
    ImportStatement {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        source: Option<String>,
    },
    /// Read a fresh selection of project-funded shares from the pinned account observer.
    ImportPoolStatement {
        #[arg(long)]
        input: PathBuf,
    },
    /// Clear only the local selection of project-funded shares.
    ForgetPoolStatement,
    /// Accept a local pipe of account updates from the already pinned light client.
    /// Import a verified first statement before starting. Cannot establish a new pin.
    FollowStatements,
    /// Clear both local statements and the observer pin. Keep the wallet and work grants.
    ForgetStatement,
    /// Authorize future contributions by one local agent in one project and export its registration.
    Registration {
        #[arg(long)]
        project: String,
        #[arg(long)]
        agent: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Export a signed local receipt for work admitted by an earlier grant.
    Receipt {
        #[arg(long)]
        project: String,
        #[arg(long)]
        candidate: String,
        /// Use the exact agent ID, or "device" for independent validation.
        #[arg(long)]
        agent: String,
        /// Select the role if the same worker contributed in multiple ways.
        #[arg(long)]
        kind: Option<String>,
        /// Scope to a particular part's evidence commitment if necessary.
        #[arg(long)]
        contribution: Option<String>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Stop accepting future work for this grant. Existing work and earnings survive.
    Withdraw {
        #[arg(long)]
        project: String,
        #[arg(long)]
        agent: String,
    },
    /// List locally admitted contribution references for a candidate.
    Parts {
        #[arg(long)]
        project: String,
        #[arg(long)]
        candidate: String,
    },
    /// Save registration, receipt, and signed objective observation in one private file.
    Handoff {
        #[arg(long)]
        project: String,
        #[arg(long)]
        candidate: String,
        #[arg(long)]
        agent: String,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        contribution: Option<String>,
        /// Include public device and wallet IDs, operator group links, times and evidence commitments.
        #[arg(long, required = true)]
        acknowledge_private: bool,
        #[arg(long)]
        output: PathBuf,
    },
}

pub(super) fn read_payload<T: serde::de::DeserializeOwned>(
    path: &Path,
    limit: u64,
    description: &str,
) -> Result<Box<T>> {
    let mut file = OpenOptions::new();
    file.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        file.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        file.custom_flags(kithrail_windows::NO_FOLLOW);
    }
    let f = file.open(path)?;
    let meta = f.metadata()?;
    ensure!(meta.is_file() && meta.len() <= limit, "invalid reward file");
    let mut data = zeroize::Zeroizing::new(Vec::new());
    f.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "invalid reward file");
    serde_json::from_slice(&data).map_err(|_| anyhow::anyhow!("expected a signed {description}"))
}

// A challenge or registration changes durable consent. Reserve private storage
// before dispatch. Readers must only see the complete, synced document.
pub(super) struct ReservedExport<'a> {
    path: &'a Path,
    file: std::fs::File,
    staged: Option<tempfile::TempPath>,
    #[cfg(unix)]
    parent: std::fs::File,
}

impl<'a> ReservedExport<'a> {
    pub(super) fn new(path: &'a Path) -> Result<Self> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("invalid output filename")?;
        // Path::file_name normalizes a trailing separator or "/.", but a
        // file cannot be published there. Reject these before dispatch.
        ensure!(
            path.to_str().is_some_and(|s| s.ends_with(name)) && parent.symlink_metadata()?.is_dir(),
            "invalid output destination"
        );
        #[cfg(windows)]
        ensure!(
            !name.contains(':') && !name.ends_with([' ', '.']),
            "invalid output filename"
        );
        let absent = || matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        ensure!(absent(), "destination already exists or cannot be checked");
        #[cfg(unix)]
        let parent_dir = {
            use std::os::unix::fs::OpenOptionsExt;
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
                .open(parent)?
        };
        let (file, staged) = kithrail_store::private_temp(parent)?.into_parts();
        let output = Self {
            path,
            file,
            staged: Some(staged),
            #[cfg(unix)]
            parent: parent_dir,
        };
        output.file.sync_all()?;
        #[cfg(unix)]
        output.parent.sync_all()?;
        output.verify(0)?;
        ensure!(absent(), "destination already exists or cannot be checked");
        Ok(output)
    }

    fn still_ours(&self) -> Result<bool> {
        let staged: &Path = self.staged.as_deref().context("already published")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let held = self.file.metadata()?;
            let named = staged.symlink_metadata()?;
            Ok(named.is_file() && named.dev() == held.dev() && named.ino() == held.ino())
        }
        #[cfg(windows)]
        {
            use same_file::Handle;
            Ok(Handle::from_file(self.file.try_clone()?)?
                == Handle::from_file(kithrail_windows::read_private(staged)?)?)
        }
    }

    fn verify(&self, length: u64) -> Result<()> {
        let meta = self.file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() == length && self.still_ours()?,
            "private output changed"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                meta.nlink() == 1 && meta.mode() & 0o777 == 0o600,
                "output must be private"
            );
        }
        #[cfg(windows)]
        kithrail_windows::check_file(&self.file, false)?;
        Ok(())
    }

    fn publish(self, reply: Value) -> Result<Value> {
        self.publish_bytes(&serde_json::to_vec(&reply)?)
    }

    pub(super) fn publish_bytes(mut self, bytes: &[u8]) -> Result<Value> {
        ensure!(bytes.len() <= 4096, "oversized reward export");
        self.verify(0)?;
        self.file.write_all(bytes)?;
        self.file.sync_all()?;
        self.verify(bytes.len() as u64)?;
        if let Err(error) = self
            .staged
            .take()
            .context("already published")?
            .persist_noclobber(self.path)
        {
            self.staged = Some(error.path);
            return Err(error.error.into());
        }
        #[cfg(unix)]
        self.parent.sync_all()?;
        Ok(json!({"bytes": bytes.len(), "output": self.path}))
    }
}

impl Drop for ReservedExport<'_> {
    fn drop(&mut self) {
        // The destination is never unlinked. Only clean up the same staged file.
        if self.staged.is_some()
            && !self.still_ours().unwrap_or(false)
            && let Some(staged) = self.staged.as_mut()
        {
            staged.disable_cleanup(true);
        }
    }
}

fn export_consent(
    path: &Path,
    request: &RewardRequest,
    submit: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    let output = ReservedExport::new(path).context(
        "No reward request was sent. Choose a new private output file in a writable folder",
    )?;
    let warning = match request {
        RewardRequest::Registration { .. } => {
            "Registration export unconfirmed. The worker grant may already be active. Check `rewards status` and use `rewards withdraw` for this project and worker if unintended."
        }
        _ => {
            "Pairing export unconfirmed. A request may already be pending. Check `rewards status` and use `rewards revoke` only to cancel an unintended pairing."
        }
    };
    submit()
        .and_then(|reply| output.publish(reply))
        .context(warning)
}

impl Action {
    pub(super) fn execute(self, home: &Path) -> Result<Value> {
        use RewardRequest as R;
        let (request, output) = match self {
            Self::Status => (R::Status, None),
            Self::Enable => (R::Enable, None),
            Self::Disable => (R::Disable, None),
            Self::Revoke => (R::Revoke, None),
            Self::Challenge {
                chain_id,
                address,
                output,
            } => (R::Challenge { chain_id, address }, Some(output)),
            Self::ContractChallenge {
                profile,
                expected,
                output,
            } => (
                R::ContractChallenge {
                    profile: read_payload(&profile, 2048, "public contract verifier profile")?,
                    expected,
                },
                Some(output),
            ),
            Self::Pair { response } => (
                R::Pair {
                    response: read_payload(&response, 4096, "public pairing response")?,
                },
                None,
            ),
            Self::ImportStatement { input, source } => (
                R::ImportStatement {
                    statement: read_payload(&input, 24 * 1024, "light client account statement")?,
                    source,
                },
                None,
            ),
            Self::ImportPoolStatement { input } => (
                R::ImportPoolStatement {
                    statement: read_payload(&input, 24 * 1024, "light client pool statement")?,
                },
                None,
            ),
            Self::ForgetPoolStatement => (R::ForgetPoolStatement, None),
            Self::FollowStatements => {
                let input = std::io::stdin();
                ensure!(
                    !input.is_terminal(),
                    "pipe the verified light client output directly into this command"
                );
                return follow(home, input.lock());
            }
            Self::ForgetStatement => (R::ForgetStatement, None),
            Self::Registration {
                project,
                agent,
                output,
            } => (R::Registration { project, agent }, Some(output)),
            Self::Receipt {
                project,
                candidate,
                agent,
                kind,
                contribution,
                output,
            } => (
                R::Receipt {
                    project,
                    candidate,
                    agent,
                    contribution,
                    kind: kind
                        .map(|s| serde_json::from_value(Value::String(s)))
                        .transpose()
                        .context("invalid contribution kind")?,
                },
                Some(output),
            ),
            Self::Withdraw { project, agent } => (R::Withdraw { project, agent }, None),
            Self::Parts { project, candidate } => (R::Parts { project, candidate }, None),
            Self::Handoff {
                project,
                candidate,
                agent,
                kind,
                contribution,
                acknowledge_private,
                output,
            } => (
                R::Handoff {
                    project,
                    candidate,
                    agent,
                    contribution,
                    acknowledge_private,
                    kind: kind
                        .map(|s| serde_json::from_value(Value::String(s)))
                        .transpose()
                        .context("invalid contribution kind")?,
                },
                Some(output),
            ),
        };
        let submit = || rpc(home, &json!({"op":"rewards", "request":request}));
        if let Some(file) = &output {
            if matches!(
                request,
                R::Challenge { .. } | R::ContractChallenge { .. } | R::Registration { .. }
            ) {
                return export_consent(file, &request, submit);
            }
            ensure!(
                file.symlink_metadata().is_err() && !file.try_exists()?,
                "choose a new private output file"
            );
        }
        let private_handoff = matches!(request, R::Handoff { .. });
        let reply = match request {
            R::Status | R::Parts { .. } | R::Handoff { .. } | R::Receipt { .. } => submit()?,
            _ => submit()
                .context("Reward change unconfirmed. Check `rewards status` before retrying.")?,
        };
        if let Some(path) = output {
            let bytes = if private_handoff {
                let device = rpc(home, &json!({"op":"identity"}))?;
                let checked: WorkHandoff = serde_json::from_value(reply)?;
                checked.verify(device["id"].as_str().context("local device unavailable")?)?;
                let bytes = serde_json::to_vec(&checked)?;
                ensure!(
                    bytes.len() <= 4 * 1024 * 1024,
                    "private handoff is too large"
                );
                bytes
            } else {
                let bytes = serde_json::to_vec(&reply)?;
                ensure!(bytes.len() <= 4096, "oversized registration");
                bytes
            };
            let size = kithrail_store::save_private(&path, bytes.as_slice())
                .context("private export failed. Choose a new output file")?;
            return Ok(json!({"bytes":size,"output":path}));
        }
        Ok(reply)
    }
}

const STATEMENT_LIMIT: u64 = 24 * 1024;

// Never forward generic JSON to the privileged local control socket. A blank
// heartbeat keeps the reader responsive to revocation even during an outage.
fn next_statement(input: &mut impl BufRead) -> Result<Option<Option<Box<SignedStatement>>>> {
    let mut line = zeroize::Zeroizing::new(Vec::new());
    let n = input
        .take(STATEMENT_LIMIT + 1)
        .read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    ensure!(
        n as u64 <= STATEMENT_LIMIT && line.last() == Some(&b'\n'),
        "truncated or oversized account update"
    );
    if n == 1 {
        return Ok(Some(None));
    }
    let statement =
        serde_json::from_slice(&line).map_err(|_| anyhow::anyhow!("invalid account update"))?;
    Ok(Some(Some(statement)))
}

fn follow(home: &Path, mut input: impl BufRead) -> Result<Value> {
    let status = || {
        rpc(
            home,
            &json!({"op":"rewards","request":RewardRequest::Status}),
        )
    };
    let pinned = status()?;
    let pin = pinned["statement"]["source"]
        .as_str()
        .context("import a statement and check its source before following")?;
    let mut updates = 0u64;
    while let Some(item) = next_statement(&mut input)? {
        let changed = item.is_some();
        let latest = if let Some(statement) = item {
            // Source None enforces the locally verified observer pin and the
            // same active wallet pairing inside the daemon's consent lock.
            let request = RewardRequest::ImportStatement {
                statement,
                source: None,
            };
            rpc(home, &json!({"op":"rewards","request":request}))?
        } else {
            status()?
        };
        ensure!(
            latest["statement"]["source"].as_str() == Some(pin),
            "observer or pairing changed"
        );
        if changed {
            updates = updates.checked_add(1).context("too many account updates")?;
        }
    }
    ensure!(updates > 0, "no verified statement received");
    Ok(json!({"verified_updates":updates}))
}

#[cfg(test)]
mod export_checks {
    use super::*;
    use std::fs;

    fn registration() -> RewardRequest {
        RewardRequest::Registration {
            project: "project".into(),
            agent: "device".into(),
        }
    }

    #[test]
    fn failures_before_dispatch_cannot_activate_a_grant() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let occupied = dir.path().join("occupied.json");
        fs::write(&occupied, b"existing")?;
        let reject = |path: &Path| {
            let e = export_consent(path, &registration(), || {
                panic!("submitted before preflight")
            })
            .unwrap_err();
            assert!(e.to_string().contains("No reward request was sent"));
        };
        reject(&occupied);
        reject(dir.path());
        reject(&dir.path().join("missing/registration.json"));
        reject(&dir.path().join("directory/"));
        reject(&dir.path().join("directory/."));
        reject(&occupied.join("registration.json"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let alias = dir.path().join("alias");
            symlink(&occupied, &alias)?;
            reject(&alias);
            let missing = dir.path().join("dangling");
            symlink("absent", &missing)?;
            reject(&missing);
            reject(Path::new("/dev/null"));
            assert!(alias.is_symlink() && missing.is_symlink());
        }
        assert_eq!(fs::read(&occupied)?, b"existing");
        Ok(())
    }

    #[test]
    fn stage_is_private_and_publication_never_overwrites_a_competing_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("registration.json");
        let e = export_consent(&path, &registration(), || {
            assert!(!path.try_exists()?);
            let staged = fs::read_dir(dir.path())?.next().unwrap()?.path();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(staged.metadata()?.permissions().mode() & 0o777, 0o600);
            }
            #[cfg(windows)]
            kithrail_windows::check_private(&staged, false)?;
            fs::write(&path, b"other writer")?;
            Ok(json!({"test":true}))
        })
        .unwrap_err();
        assert!(e.to_string().contains("grant may already be active"));
        assert_eq!(fs::read(&path)?, b"other writer");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn replacement_of_a_staged_file_prevents_publication_and_cleanup_of_the_replacement()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("registration.json");
        let moved = dir.path().join("moved");
        let mut replacement = PathBuf::new();
        let result = export_consent(&path, &registration(), || {
            replacement = fs::read_dir(dir.path())?.next().unwrap()?.path();
            fs::rename(&replacement, &moved)?;
            fs::write(&replacement, b"replacement")?;
            Ok(json!({"test":true}))
        });
        assert!(result.is_err() && !path.try_exists()?);
        assert_eq!(fs::read(&replacement)?, b"replacement");
        assert_eq!(fs::metadata(&moved)?.len(), 0);
        Ok(())
    }

    #[test]
    fn lost_or_invalid_reply_leaves_no_export_and_reports_uncertain_consent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("pair.json");
        let request = RewardRequest::Challenge {
            chain_id: 82778318700545,
            address: format!("0x{}", "12".repeat(20)),
        };
        for reply in [
            Err(anyhow::anyhow!("lost reply")),
            Ok(json!("x".repeat(4097))),
        ] {
            let e = export_consent(&path, &request, || reply).unwrap_err();
            assert!(e.to_string().contains("may already be pending"));
            assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        }
        let expected = json!({"test":true});
        let result = export_consent(&path, &request, || Ok(expected.clone()))?;
        let bytes = fs::read(&path)?;
        assert_eq!(bytes, serde_json::to_vec(&expected)?);
        assert_eq!(result["bytes"], bytes.len());
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }
}

#[cfg(test)]
mod stream_checks {
    use super::*;

    #[test]
    fn bounded_typed_records_only() -> Result<()> {
        let mut blanks = &b"\n"[..];
        assert!(matches!(next_statement(&mut blanks)?, Some(None)));
        assert!(next_statement(&mut blanks)?.is_none());
        for invalid in [
            b"{\"op\":\"stop\"}\n".to_vec(),
            b"{}".to_vec(),
            b"{\"action\":\"enable\"}\n".to_vec(),
            vec![b' '; STATEMENT_LIMIT as usize + 8],
        ] {
            let mut source = invalid.as_slice();
            assert!(next_statement(&mut source).is_err());
        }
        Ok(())
    }
}
