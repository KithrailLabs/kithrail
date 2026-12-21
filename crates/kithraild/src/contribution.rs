//! Explicit local export. No wallet, remote endpoint, payment or publisher
//! permission is available to this command.
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use kithrail_core::{CONTRIBUTION_DOMAIN, CONTRIBUTION_LIMIT, ContributionStatement};
use kithrail_identity::Signed;
use kithrail_protocol::rpc;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

type Receipt = Signed<ContributionStatement>;

#[derive(Subcommand)]
pub(super) enum Action {
    /// List candidate IDs, current gates and locally missing evidence. Read-only.
    List {
        project: String,
        /// Continue after the last candidate ID from the previous page.
        #[arg(long)]
        after: Option<String>,
    },
    /// Sign the local projection of a candidate and create a new private JSON file.
    Export {
        project: String,
        candidate: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Check a pinned observer and project scope offline. Supply both local IDs
    /// to require that the receipt still matches this node's current projection.
    Verify {
        file: PathBuf,
        #[arg(long)]
        issuer: String,
        #[arg(long)]
        scope: String,
        #[arg(long, requires = "candidate")]
        project: Option<String>,
        #[arg(long, requires = "project")]
        candidate: Option<String>,
    },
}

fn verify(receipt: &Receipt, issuer: &str, scope: &str) -> Result<()> {
    receipt.value.validate(issuer, scope)?;
    receipt.verify(CONTRIBUTION_DOMAIN, issuer)
}

fn observe(dir: &Path, project: &str, candidate: &str) -> Result<Receipt> {
    let reply = rpc(
        dir,
        &json!({"op":"contribution","project":project,"candidate":candidate}),
    )?;
    let receipt: Receipt = serde_json::from_value(reply)?;
    verify(&receipt, &receipt.value.issuer, &receipt.value.scope)?;
    Ok(receipt)
}

fn save(path: &Path, receipt: &Receipt) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let data = serde_json::to_vec(receipt)?;
    ensure!(data.len() <= CONTRIBUTION_LIMIT, "receipt too large");
    let mut private = NamedTempFile::new_in(parent)?;
    private
        .as_file()
        .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    private.write_all(&data)?;
    private.as_file().sync_all()?;
    private
        .persist_noclobber(path)
        .context("choose a new file for this receipt")?;
    File::open(parent)?.sync_all()?;
    Ok(())
}
fn read(path: &Path) -> Result<Receipt> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= CONTRIBUTION_LIMIT as u64,
        "invalid receipt file"
    );
    let mut data = Vec::new();
    File::open(path)?
        .take(CONTRIBUTION_LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= CONTRIBUTION_LIMIT, "receipt too large");
    Ok(serde_json::from_slice(&data)?)
}
impl Action {
    pub(super) fn execute(self, dir: &Path) -> Result<Value> {
        let (receipt, compared) = match self {
            Self::List { project, after } => {
                return rpc(
                    dir,
                    &json!({"op":"contributions","project":project,"after":after}),
                );
            }
            Self::Export {
                project,
                candidate,
                output,
            } => {
                let receipt = observe(dir, &project, &candidate)?;
                save(&output, &receipt)?;
                (receipt, true)
            }
            Self::Verify {
                file,
                issuer,
                scope,
                project,
                candidate,
            } => {
                let receipt = read(&file)?;
                verify(&receipt, &issuer, &scope)?;
                let compared = if let (Some(project), Some(candidate)) = (project, candidate) {
                    let mut local = observe(dir, &project, &candidate)?.value;
                    // The local observer may be a different authorized device.
                    local.issuer = issuer;
                    ensure!(
                        local == receipt.value && local.current,
                        "historical or different proposal, review, or evidence"
                    );
                    true
                } else {
                    false
                };
                (receipt, compared)
            }
        };
        Ok(json!({
            "receipt": receipt.hash(),
            "issuer": receipt.value.issuer,
            "scope": receipt.value.scope,
            "gate_at_issue": receipt.value.gate,
            "current_at_issue": receipt.value.current,
            "repository_receipts": receipt.value.repository_receipts,
            "checked_local_projection": compared,
            "checks_reproduced": false,
            "payment_authorized": false,
            "contributions": receipt.value.parts.len()
        }))
    }
}
