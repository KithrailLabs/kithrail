//! Import locally stored, standalone Ollama GGUF weights into the Rust
//! inference cache. Nothing here invokes Ollama or changes its model store.
use super::{Model, catalog};
use anyhow::{Context, Result, ensure};
use kithrail_core::{digest, now};
use kithrail_identity::{Identity, Signed};
use serde::{Deserialize, Serialize};
use std::{fs::File, path::Path};
use tokio_util::sync::CancellationToken;

mod gguf;
pub mod hub;
#[cfg(unix)]
mod library;
mod license;
use kithrail_core::ModelLicense;
#[cfg(unix)]
pub use library::Library;

const DOMAIN: &str = "kithrail.local-ollama-import.verified-license.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    /// Only shown locally. A tag can identify a private registry or project.
    pub reference: String,
    pub model: Model,
    pub architecture: String,
    pub manifest_sha256: String,
    pub license_sha256: Vec<String>,
    pub built_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formatter: Option<hub::Format>,
}

impl Candidate {
    fn from_weights(
        reference: &str,
        manifest_sha256: String,
        license_sha256: Vec<String>,
        info: gguf::Info,
        sha256: String,
        bytes: u64,
        terms: Option<ModelLicense>,
    ) -> Result<Self> {
        let built_in = catalog()?.into_iter().find(|m| m.sha256 == sha256);
        let approved = if let Some(m) = &built_in {
            let id = ModelLicense::parse(&m.license)?;
            ensure!(
                terms.is_none_or(|t| t == id),
                "The license in the Ollama store conflicts with the signed model catalog."
            );
            id
        } else {
            terms.context("No verifiable license file for these weights. Choose an Ollama tag with complete license terms.")?
        };
        ensure!(
            info.license
                .as_deref()
                .is_none_or(|name| name == approved.id()),
            "The GGUF license conflicts with the verified license terms. Review the original weights."
        );
        let architecture = info.architecture;
        let model = if let Some(m) = &built_in {
            ensure!(
                m.bytes == bytes,
                "Weight size differs from the built-in catalog"
            );
            m.clone()
        } else {
            // Use a content identity across retags, computers, and restarts.
            // Ollama labels never become prompt text or shared agent identities.
            Model {
                name: format!("{}-{}", architecture, &sha256[..32]),
                family: info.family.to_owned(),
                license: approved.to_string(),
                file: format!("{sha256}.gguf"),
                source: format!("ollama:sha256:{sha256}"),
                sha256,
                bytes,
                ram_mib: info.ram_mib,
                context: info.context,
                skills: [
                    "classify",
                    "plan",
                    "draft",
                    "implement",
                    "review",
                    "assist",
                    "discover",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            }
        };
        Ok(Self {
            reference: reference.to_owned(),
            model,
            architecture,
            manifest_sha256,
            license_sha256,
            built_in: built_in.is_some(),
            formatter: None,
        })
    }

    pub fn fingerprint(&self) -> String {
        digest(&(DOMAIN, self))
    }
}

#[derive(Debug, Serialize)]
pub struct Entry {
    pub reference: String,
    pub candidate: Option<Candidate>,
    pub expected: Option<String>,
    pub reason: Option<String>,
}

impl Entry {
    #[cfg(unix)]
    fn available(candidate: Candidate) -> Self {
        Self {
            reference: candidate.reference.clone(),
            expected: Some(candidate.fingerprint()),
            candidate: Some(candidate),
            reason: None,
        }
    }
    #[cfg(unix)]
    fn blocked(reference: &str, reason: String) -> Self {
        Self {
            reference: reference.to_owned(),
            candidate: None,
            expected: None,
            reason: Some(reason),
        }
    }
    pub fn block(&mut self, reason: String) {
        self.reason = Some(reason);
        self.expected = None;
    }
}

/// The descriptor was opened relative to the selected store. Never re-resolve
/// a path supplied by an untrusted manifest after the user has approved it.
pub struct Prepared {
    candidate: Candidate,
    file: File,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub candidate: Candidate,
    pub accepted_at: u64,
}

/// This proof is reconstructed solely from the local device signature. It
/// cannot be deserialized from settings, project input or peer messages.
#[derive(Clone, Debug)]
pub struct Authorized(std::sync::Arc<Candidate>);

impl Authorized {
    pub fn verify(receipt: &Signed<Receipt>, device: &str) -> Result<Self> {
        receipt
            .verify(DOMAIN, device)
            .context("This device did not authorize these imported weights")?;
        Ok(Self(std::sync::Arc::new(receipt.value.candidate.clone())))
    }
    pub fn candidate(&self) -> &Candidate {
        &self.0
    }
}

impl Prepared {
    pub fn check(&self, expected: &str, accept_license: bool) -> Result<&Candidate> {
        ensure!(
            self.candidate.fingerprint() == expected,
            "Ollama tag or metadata changed. Scan again and review the new model."
        );
        ensure!(
            accept_license,
            "Review the model license and confirm you have permission to use these weights."
        );
        Ok(&self.candidate)
    }

    pub async fn import(
        self,
        identity: &Identity,
        approval: (&str, bool),
        cache: &Path,
        quota: u64,
        cancel: &CancellationToken,
        received: impl FnMut(u64),
    ) -> Result<Signed<Receipt>> {
        self.check(approval.0, approval.1)?;
        ensure!(!cancel.is_cancelled(), "Import cancelled");
        let model = &self.candidate.model;
        let dest = model.target(cache, quota).await?;
        let input = tokio::fs::File::from_std(self.file);
        model.copy_to_cache(input, &dest, cancel, received).await?;
        let candidate = self.candidate;
        // A concurrent modification of the original file cannot change the
        // metadata we authorize. Re-read the hash-verified private copy.
        let checked = tokio::task::spawn_blocking(move || -> Result<_> {
            let stored = std::fs::File::open(dest)?;
            let info = gguf::inspect(&stored, candidate.model.bytes)?;
            let copy = Candidate::from_weights(
                &candidate.reference,
                candidate.manifest_sha256.clone(),
                candidate.license_sha256.clone(),
                info,
                candidate.model.sha256.clone(),
                candidate.model.bytes,
                Some(ModelLicense::parse(&candidate.model.license)?),
            )?;
            ensure!(
                copy == candidate,
                "Weight metadata changed during import. Scan and review the model again."
            );
            Ok(copy)
        })
        .await??;
        ensure!(!cancel.is_cancelled(), "Import cancelled");
        Ok(identity.sign(
            DOMAIN,
            Receipt {
                candidate: checked,
                accepted_at: now(),
            },
        ))
    }
}

#[cfg(test)]
mod fixture;
#[cfg(all(test, unix))]
mod tests;
