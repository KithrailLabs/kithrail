//! Weights-only discovery. The owner supplies publisher names, never URLs,
//! credentials, commands, prompts or a remote loader. Only a verified file in
//! the temporary trial directory can reach the isolated native worker.
use super::{Authorized, Candidate, DOMAIN, Receipt, gguf, license};
use anyhow::{Context, Result, bail, ensure};
use kithrail_core::{ModelLicense, ModelLicenses, now, valid_hash};
use kithrail_identity::{Identity, Signed};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

mod format;
mod metadata;
pub use format::Format;
pub(super) use format::Markers;
use metadata::{Card, Entry};
const ORIGIN: &str = "https://huggingface.co";
const MAX_SOURCES: usize = 6;
const MAX_TERMS: usize = 128 * 1024;
const MAX_METADATA: usize = 8 * 1024 * 1024;
const MAX_REQUESTS: usize = 32;

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
pub fn publisher(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn component(value: &str) -> bool {
    (1..=160).contains(&value.len())
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && !value.contains("..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Match the exact publisher and repository syntax before considering a
/// referral. Downloading still requires independent metadata and terms checks.
pub fn approved(repo: &str, publishers: &BTreeSet<String>) -> bool {
    repo.split_once('/').is_some_and(|(owner, name)| {
        publisher(owner) && publishers.contains(owner) && component(name)
    })
}

fn pinned(revision: &str) -> bool {
    revision.len() == 40
        && revision
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn delivery(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some(
                "huggingface.co"
                    | "cdn-lfs.huggingface.co"
                    | "cdn-lfs.hf.co"
                    | "cdn-lfs-us-1.hf.co"
                    | "cdn-lfs-eu-1.hf.co"
                    | "us.aws.cdn.hf.co"
                    | "us.gcp.cdn.hf.co"
                    | "cas-bridge.xethub.hf.co"
            )
        )
}

fn client(files: bool) -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(if files { 1800 } else { 30 }))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() < 4
                && delivery(attempt.url())
                && (files || attempt.url().host_str() == Some("huggingface.co"))
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()?)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    pub repository: String,
    pub revision: String,
    pub file: String,
    pub license: ModelLicense,
    pub sha256: String,
    pub text: String,
    pub bases: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    pub chain: Vec<Terms>,
}

impl Proof {
    /// Inspect the tensor descriptors of either a staged trial or an
    /// existing signed import. Worker launch separately verifies the digest.
    pub fn tensor_kinds(&self, path: &Path) -> Result<BTreeSet<u32>> {
        let metadata = path.symlink_metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() == self.bytes,
            "invalid weight file"
        );
        Ok(gguf::inspect_trial(&std::fs::File::open(path)?, self.bytes)?.tensor_kinds)
    }

    /// A signed import binds all of the text and every pinned revision,
    /// including the links between the quantization and its declared bases.
    pub fn verify(&self, candidate: &Candidate) -> Result<()> {
        ensure!(
            !self.chain.is_empty()
                && self.chain.len() <= MAX_SOURCES
                && sha(&serde_json::to_vec(self)?) == candidate.manifest_sha256
                && self.sha256 == candidate.model.sha256
                && self.bytes == candidate.model.bytes
                && candidate.model.source == format!("hub:sha256:{}", self.sha256)
                && self.chain.len() == candidate.license_sha256.len(),
            "Missing or modified model provenance"
        );
        for (source, hash) in self.chain.iter().zip(&candidate.license_sha256) {
            ensure!(
                &source.sha256 == hash
                    && sha(source.text.as_bytes()) == *hash
                    && source.license.id() == candidate.model.license
                    && license::recognize(source.text.as_bytes())? == source.license,
                "License history does not match the signed weights"
            );
        }
        Ok(())
    }
}

/// A peer may suggest content, never an authority or source URL.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub repository: String,
    pub revision: String,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    pub license: ModelLicense,
    pub manifest_sha256: String,
}
impl Pin {
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.repository
                .split_once('/')
                .is_some_and(|(a, b)| publisher(a) && component(b))
                && pinned(&self.revision)
                && component(&self.file)
                && self.file.to_ascii_lowercase().ends_with(".gguf")
                && ((1 << 20)..=(16u64 << 30)).contains(&self.bytes)
                && valid_hash(&self.sha256)
                && valid_hash(&self.manifest_sha256),
            "Invalid model citation"
        );
        Ok(())
    }
}
impl Proof {
    pub fn pin(&self) -> Result<Pin> {
        let first = self.chain.first().context("Missing source")?;
        let pin = Pin {
            repository: first.repository.clone(),
            revision: first.revision.clone(),
            file: self.file.clone(),
            bytes: self.bytes,
            sha256: self.sha256.clone(),
            license: first.license,
            manifest_sha256: sha(&serde_json::to_vec(self)?),
        };
        pin.check()?;
        Ok(pin)
    }
}

pub struct Hub {
    publishers: BTreeSet<String>,
    allowed: ModelLicenses,
    metadata: Client,
    remaining: usize,
    requests: usize,
}
impl Hub {
    pub fn new(publishers: BTreeSet<String>, allowed: ModelLicenses) -> Result<Self> {
        ensure!(
            (1..=6).contains(&publishers.len()) && publishers.iter().all(|s| publisher(s)),
            "Enter one to six exact Hugging Face publisher names"
        );
        ensure!(
            !allowed.0.is_empty(),
            "No permitted model license for this project"
        );
        Ok(Self {
            publishers,
            allowed,
            metadata: client(false)?,
            remaining: MAX_METADATA,
            requests: MAX_REQUESTS,
        })
    }

    async fn read(&mut self, url: Url, maximum: usize) -> Result<Vec<u8>> {
        ensure!(
            delivery(&url) && url.host_str() == Some("huggingface.co"),
            "Invalid metadata origin"
        );
        let bound = self.remaining.min(maximum);
        ensure!(
            self.requests > 0 && bound > 0,
            "Trial metadata allowance reached"
        );
        self.requests -= 1;
        let mut resp = self
            .metadata
            .get(url)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        ensure!(
            resp.status() == reqwest::StatusCode::OK,
            "Could not read public model metadata ({})",
            resp.status().as_u16()
        );
        ensure!(
            resp.content_length().is_none_or(|len| len <= bound as u64),
            "Model metadata exceeds the inspection limit"
        );
        let mut out = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(reqwest::Error::without_url)? {
            self.remaining = self.remaining.saturating_sub(chunk.len());
            ensure!(
                out.len() + chunk.len() <= bound,
                "Model metadata exceeds the inspection limit"
            );
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    /// Deliberately independent of the target task, project, skills and prompts.
    pub async fn list(&mut self, owner: &str, recent: bool) -> Result<Vec<String>> {
        ensure!(self.publishers.contains(owner), "Publisher is not approved");
        let mut url = Url::parse(&format!("{ORIGIN}/api/models"))?;
        url.query_pairs_mut()
            .append_pair("author", owner)
            .append_pair("filter", "gguf")
            .append_pair("limit", "80")
            .append_pair("direction", "-1")
            .append_pair("sort", if recent { "lastModified" } else { "downloads" });
        let bytes = self.read(url, 1024 * 1024).await?;
        let entries: Vec<Entry> = serde_json::from_slice(&bytes)?;
        Ok(entries
            .into_iter()
            .take(80)
            .filter(|e| e.eligible(owner, &self.publishers, &self.allowed))
            .map(|e| e.id)
            .collect())
    }

    async fn card(&mut self, repo: &str) -> Result<Card> {
        ensure!(
            approved(repo, &self.publishers),
            "A declared base is outside the approved publishers"
        );
        let url = Url::parse(&format!("{ORIGIN}/api/models/{repo}?blobs=true"))?;
        let bytes = self.read(url, 1024 * 1024).await?;
        let card: Card = serde_json::from_slice(&bytes)?;
        card.check(repo)?;
        Ok(card)
    }

    async fn terms(&mut self, card: &Card) -> Result<Terms> {
        let declaration = card.declaration(&self.publishers)?;
        self.allowed
            .require(declaration.license, "The current trial policy")?;
        let bytes = self
            .read(
                Url::parse(&format!(
                    "{ORIGIN}/{}/resolve/{}/{}",
                    card.id, card.sha, declaration.file
                ))?,
                MAX_TERMS,
            )
            .await?;
        declaration.verify(card, bytes)
    }

    /// Reject mixed terms. A v1 peer can only attest to a single weight
    /// license, so collapsing several different IDs would hide obligations.
    pub async fn inspect(
        &mut self,
        repository: &str,
        max_bytes: u64,
        excluded: &BTreeSet<String>,
        pick: u64,
    ) -> Result<Offer> {
        let card = self.card(repository).await?;
        self.finish_card(card, max_bytes, excluded, pick).await
    }

    pub async fn reproduce(
        &mut self,
        pin: &Pin,
        max_bytes: u64,
        excluded: &BTreeSet<String>,
    ) -> Result<Offer> {
        pin.check()?;
        self.allowed.require(pin.license, "Trial policy")?;
        ensure!(
            pin.bytes <= max_bytes && !excluded.contains(&pin.sha256),
            "Outside the current trial allowance"
        );
        let mut card = self.card(&pin.repository).await?;
        ensure!(
            card.sha == pin.revision,
            "The reported model revision has changed"
        );
        card.retain_weight(&pin.sha256);
        let offer = self.finish_card(card, max_bytes, excluded, 0).await?;
        ensure!(
            offer.proof().pin()? == *pin,
            "The model, license or declared sources changed since the report"
        );
        Ok(offer)
    }

    async fn finish_card(
        &mut self,
        card: Card,
        max_bytes: u64,
        excluded: &BTreeSet<String>,
        pick: u64,
    ) -> Result<Offer> {
        let repository = &card.id;
        let (file, sha256, bytes) = card.select(max_bytes, excluded, pick)?;
        let root = self.terms(&card).await?;
        let mut pending = root.bases.clone();
        let mut chain = vec![root];
        let mut seen = BTreeSet::from([repository.to_owned()]);
        while let Some(repo) = pending.pop() {
            ensure!(
                seen.insert(repo.clone()),
                "Repeated or circular model ancestry needs manual review"
            );
            ensure!(
                seen.len() <= MAX_SOURCES,
                "Too many upstream licenses for an automatic trial"
            );
            let base = self.card(&repo).await?;
            let terms = self
                .terms(&base)
                .await
                .with_context(|| format!("Could not verify the terms on {repo}"))?;
            ensure!(
                terms.license == chain[0].license,
                "Mixed licenses on {repository} ({}) and {repo} ({}) need manual review",
                chain[0].license,
                terms.license
            );
            pending.extend(terms.bases.iter().cloned());
            chain.push(terms);
        }
        Ok(Offer(Proof {
            file,
            sha256,
            bytes,
            chain,
        }))
    }
}

/// Only this module constructs an offer. A webview, peer, stored configuration
/// or model response cannot supply a URL or deserialize one into authority.
pub struct Offer(Proof);
pub struct Trial {
    pub proof: Proof,
    pub signed: Signed<Receipt>,
    pub path: PathBuf,
    pub authorized: Authorized,
    _dir: tempfile::TempDir,
}
impl Trial {
    /// GGML ordinals from validated tensor descriptors. A name such as
    /// "Q4" alone cannot describe mixed quantization accurately.
    pub fn tensor_kinds(&self) -> Result<BTreeSet<u32>> {
        self.proof.tensor_kinds(&self.path)
    }
}
impl Offer {
    pub fn proof(&self) -> &Proof {
        &self.0
    }

    pub async fn download(
        self,
        identity: &Identity,
        dir: tempfile::TempDir,
        quota: u64,
        cancel: &CancellationToken,
        mut progress: impl FnMut(u64),
    ) -> Result<Trial> {
        let proof = self.0;
        let origin = &proof.chain[0];
        ensure!(
            !cancel.is_cancelled() && proof.bytes <= quota,
            "Model download denied"
        );
        let url = format!(
            "{ORIGIN}/{}/resolve/{}/{}",
            origin.repository, origin.revision, proof.file
        );
        let path = dir.path().join(format!("{}.gguf", proof.sha256));
        let mut options = tokio::fs::OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        let mut out = options.create_new(true).write(true).open(&path).await?;
        let mut hash = Sha256::new();
        let mut written = 0u64;
        let files = client(true)?;
        let mut stream = tokio::select! {
            _=cancel.cancelled()=>bail!("Trial cancelled"),
            response=files.get(url).send()=>response.map_err(reqwest::Error::without_url)?,
        };
        ensure!(
            stream.status() == reqwest::StatusCode::OK
                && stream.content_length().is_none_or(|len| len == proof.bytes),
            "The weight server did not return the advertised file (HTTP {})",
            stream.status().as_u16()
        );
        loop {
            let chunk = tokio::select! {
                _=cancel.cancelled()=>bail!("Trial cancelled"),
                data=stream.chunk()=>data.map_err(reqwest::Error::without_url)?,
            };
            let Some(chunk) = chunk else { break };
            written += chunk.len() as u64;
            ensure!(
                written <= proof.bytes,
                "Weight transfer exceeded its reservation"
            );
            out.write_all(&chunk).await?;
            hash.update(&chunk);
            progress(written);
        }
        ensure!(
            written == proof.bytes && hex::encode(hash.finalize()) == proof.sha256,
            "Weight size or SHA-256 mismatch"
        );
        out.flush().await?;
        out.sync_all().await?;
        drop(out);
        let file = path.clone();
        let (mut candidate, proof) =
            tokio::task::spawn_blocking(move || Self::examine(&file, proof)).await??;
        candidate.model.source = format!("hub:sha256:{}", proof.sha256);
        proof.verify(&candidate)?;
        ensure!(!cancel.is_cancelled(), "Trial cancelled");
        let signed = identity.sign(
            DOMAIN,
            Receipt {
                candidate,
                accepted_at: now(),
            },
        );
        let authorized = Authorized::verify(&signed, &identity.id())?;
        Ok(Trial {
            proof,
            signed,
            path,
            authorized,
            _dir: dir,
        })
    }

    fn examine(file: &Path, proof: Proof) -> Result<(Candidate, Proof)> {
        let info = gguf::inspect_trial(&std::fs::File::open(file)?, proof.bytes)?;
        let format = info
            .format
            .context("The tokenizer is not compatible with a trusted local template")?;
        let name = format!("{}/{}", proof.chain[0].repository, proof.file);
        let mut candidate = Candidate::from_weights(
            &name,
            sha(&serde_json::to_vec(&proof)?),
            proof.chain.iter().map(|t| t.sha256.clone()).collect(),
            info,
            proof.sha256.clone(),
            proof.bytes,
            Some(proof.chain[0].license),
        )?;
        candidate.formatter = Some(format);
        ensure!(!candidate.built_in, "This model is already available");
        Ok((candidate, proof))
    }
}

#[cfg(test)]
mod tests;
