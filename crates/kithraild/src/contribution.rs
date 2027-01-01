//! Explicit local export. No wallet, remote endpoint, payment or publisher
//! permission is available to this command.
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use kithrail_core::{
    ATTESTATION_DOMAIN, CONTRIBUTION_DOMAIN, CONTRIBUTION_LIMIT, ContributionStatement, FarmRoster,
    FindingObservation, ObjectiveObservation, REGRESSION_DOMAIN, ROSTER_DOMAIN, digest,
};
use kithrail_identity::Signed;
use kithrail_protocol::rpc;
use kithrail_runtime::{PublicTaskListing, farm_files::private_input};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

mod benchmark;
type Receipt = Signed<ContributionStatement>;

#[derive(Subcommand)]
pub(super) enum Action {
    /// Opt in to one private two-operator comparison, with no wallet authority.
    Benchmark {
        #[command(subcommand)]
        operation: benchmark::Operation,
    },
    /// Export an owner-signed project scope, objective and independent operator roster.
    Brief {
        project: String,
        objective: String,
        /// Signed public listing for one funded implementation. Never pass an invitation.
        #[arg(long)]
        public_listing: Option<PathBuf>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Recheck a complete objective and sign its current evidence for one request.
    Attest {
        project: String,
        objective: String,
        #[arg(long)]
        challenge: String,
        /// The same signed public listing used for the owner's original brief.
        #[arg(long)]
        public_listing: Option<PathBuf>,
        #[arg(long)]
        output: PathBuf,
    },
    /// Sign a confirmed failure without approving its rejected change.
    Finding {
        #[arg(long)]
        project: String,
        #[arg(long)]
        candidate: String,
        #[arg(long)]
        contribution: String,
        #[arg(long)]
        challenge: String,
        /// Contains operator group relationships and evidence commitments.
        #[arg(long)]
        output: PathBuf,
    },
    /// Owner inspection of a private mapping before signing. No payment or wallet authority.
    AuthorizeRoster {
        #[arg(long)]
        project: String,
        #[arg(long)]
        objective: String,
        /// A private, typed commissioning request.
        #[arg(long)]
        request: PathBuf,
        /// Single-use confirmation from the preview, valid for at most ten minutes.
        #[arg(long, requires = "output")]
        approve: Option<String>,
        /// Save the signed mapping in a new private file only after approval.
        #[arg(long, requires = "approve")]
        output: Option<PathBuf>,
    },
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

fn save(path: &Path, receipt: &impl serde::Serialize) -> Result<()> {
    let data = serde_json::to_vec(receipt)?;
    ensure!(data.len() <= CONTRIBUTION_LIMIT, "receipt too large");
    kithrail_store::save_private(path, &data[..]).context("choose a new file for this receipt")?;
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
    fn objective(
        dir: &Path,
        project: String,
        objective: String,
        challenge: Option<String>,
        public_listing: Option<PathBuf>,
        output: PathBuf,
    ) -> Result<Value> {
        let mut request = json!({
            "op":"attest_outcome","project":project,"objective":objective,"challenge":challenge
        });
        if let Some(path) = public_listing {
            let listing: Signed<PublicTaskListing> =
                serde_json::from_slice(&private_input(&path, 4096)?)?;
            request["public_listing"] = serde_json::to_value(listing)?;
        }
        let signed: Signed<ObjectiveObservation> = serde_json::from_value(rpc(dir, &request)?)?;
        let value = &signed.value;
        signed.verify(ATTESTATION_DOMAIN, &value.observer)?;
        ensure!(
            value.version == 1
                && value.result.as_ref().map(|s| &s.challenge) == challenge.as_ref()
                && (challenge.is_some() || value.observer == value.brief.owner),
            "unexpected objective response"
        );
        save(&output, &signed)?;
        Ok(
            json!({"observer":value.observer,"owner":value.brief.owner,"scope":value.brief.scope,
            "objective":value.brief.objective,"brief":digest(&value.brief),"result":value.result.as_ref().map(digest),
            "tasks":value.result.as_ref().map(|r|r.tasks.len()),"findings":value.result.as_ref().map(|r|r.findings.len()),
            "payment_authorized":false}),
        )
    }
    pub(super) fn execute(self, dir: &Path) -> Result<Value> {
        let (receipt, compared) = match self {
            Self::Benchmark { operation } => return operation.execute(dir),
            Self::Brief {
                project,
                objective,
                public_listing,
                output,
            } => return Self::objective(dir, project, objective, None, public_listing, output),
            Self::Attest {
                project,
                objective,
                challenge,
                public_listing,
                output,
            } => {
                return Self::objective(
                    dir,
                    project,
                    objective,
                    Some(challenge),
                    public_listing,
                    output,
                );
            }
            Self::Finding {
                project,
                candidate,
                contribution,
                challenge,
                output,
            } => {
                let signed: Signed<FindingObservation> = serde_json::from_value(rpc(
                    dir,
                    &json!({"op":"attest_finding","project":project,"candidate":candidate,
                        "contribution":contribution,"challenge":challenge}),
                )?)?;
                let value = &signed.value;
                signed.verify(REGRESSION_DOMAIN, &value.observer)?;
                value.validate(&challenge, &contribution)?;
                save(&output, &signed)?;
                return Ok(json!({"observer":value.observer,"scope":value.brief.scope,
                    "objective":value.brief.objective,"result":digest(&value.result),
                    "payment_authorized":false}));
            }
            Self::AuthorizeRoster {
                project,
                objective,
                request,
                approve,
                output,
            } => {
                let bytes = super::farm::private_input(&request, CONTRIBUTION_LIMIT)?;
                let roster: FarmRoster = serde_json::from_slice(&bytes)
                    .map_err(|_| anyhow::anyhow!("invalid commissioning request"))?;
                let value = rpc(
                    dir,
                    &json!({"op":"authorize_roster","project":project,"objective":objective,
                    "request":roster,"approve":approve}),
                )?;
                let Some(output) = output else {
                    ensure!(
                        value["request"] == serde_json::to_value(&roster)?
                            && value["fingerprint"] == digest(&(ROSTER_DOMAIN, &roster))
                            && value["approval"]
                                .as_str()
                                .is_some_and(kithrail_core::valid_hash),
                        "unexpected private mapping preview"
                    );
                    return Ok(value);
                };
                let signed: Signed<FarmRoster> = serde_json::from_value(value)?;
                ensure!(
                    signed.value == roster,
                    "the accepted operator mapping changed"
                );
                signed.verify(ROSTER_DOMAIN, &roster.brief.owner)?;
                save(&output, &signed)?;
                return Ok(
                    json!({"owner":roster.brief.owner,"objective":roster.brief.objective,
                    "fingerprint":digest(&(ROSTER_DOMAIN,&roster)),"expires_at":roster.expires_at,
                    "payment_authorized":false}),
                );
            }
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
