//! Node-only model provisioning, runtime monitoring and inference.
use anyhow::{Context, Result, bail, ensure};
use kithrail_core::{valid_hash, valid_name};
use kithrail_identity::Signed;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub name: String,
    pub family: String,
    pub license: String,
    pub source: String,
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    pub ram_mib: u32,
    pub context: u32,
    pub skills: Vec<String>,
}

pub fn verify_catalog(bytes: &[u8], key: &str) -> Result<Vec<Model>> {
    let list: Signed<Vec<Model>> = serde_json::from_slice(bytes)?;
    list.verify("models", key)?;
    let mut unique = std::collections::HashSet::new();
    for m in &list.value {
        let url = reqwest::Url::parse(&m.source)?;
        ensure!(
            url.scheme() == "https"
                && url.host_str() == Some("huggingface.co")
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path().ends_with(&format!("/{}", m.file)),
            "unapproved model origin"
        );
        ensure!(
            valid_name(&m.name)
                && valid_name(&m.file)
                && m.file.ends_with(".gguf")
                && unique.insert(&m.name)
                && valid_hash(&m.sha256)
                && matches!(m.license.as_str(), "Apache-2.0" | "MIT")
                && (64..=1 << 40).contains(&m.bytes)
                && (512..=1_048_576).contains(&m.context),
            "unsupported model"
        );
    }
    Ok(list.value)
}

impl Model {
    async fn open_weights(&self, path: &Path) -> Result<tokio::fs::File> {
        // Hash with a separate descriptor on every launch. Do not pre-fill
        // the Mac's file cache with a multi-GiB second copy just as the
        // inference process allocates its own tensors.
        let mut options = tokio::fs::OpenOptions::new();
        #[cfg(unix)]
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        #[cfg(windows)]
        options.custom_flags(kithrail_windows::NO_FOLLOW);
        let stream = options.read(true).open(path).await?;
        let metadata = stream.metadata().await?;
        ensure!(
            metadata.is_file() && self.bytes >= 4 && metadata.len() == self.bytes,
            "wrong weight size or invalid file"
        );
        #[cfg(target_os = "macos")]
        if self.bytes >= 256 * 1024 * 1024 {
            use std::os::fd::AsRawFd;
            // SAFETY: the open descriptor outlives the call. F_NOCACHE accepts
            // an integer flag. A volume without this hint still gets a full hash.
            let _ = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_NOCACHE, 1) };
        }
        Ok(stream)
    }
    pub async fn verify(&self, path: &Path) -> Result<()> {
        let mut stream = self.open_weights(path).await?;
        let mut hash = Sha256::new();
        let mut data = vec![0; 1024 * 1024];
        let mut remaining = self.bytes;
        while remaining != 0 {
            let n = remaining.min(data.len() as u64) as usize;
            stream.read_exact(&mut data[..n]).await?;
            if remaining == self.bytes {
                ensure!(data[..4] == *b"GGUF", "unknown weight format");
            }
            hash.update(&data[..n]);
            remaining -= n as u64;
        }
        ensure!(
            stream.read(&mut data[..1]).await? == 0 && hex::encode(hash.finalize()) == self.sha256,
            "weight integrity failure"
        );
        Ok(())
    }
    async fn target(&self, cache: &Path, quota: u64) -> Result<PathBuf> {
        ensure!(
            self.bytes <= quota && valid_hash(&self.sha256),
            "insufficient model transfer allowance"
        );
        tokio::fs::create_dir_all(cache).await?;
        ensure!(
            tokio::fs::symlink_metadata(cache).await?.is_dir(),
            "expected a private model directory"
        );
        Ok(cache.join(format!("{}.gguf", self.sha256)))
    }

    /// Import a file carried from another computer. The signed local catalog
    /// determines the size, name, and digest. Never execute or fetch anything
    /// from the supplied directory. A valid cached copy wins on a retry.
    pub async fn provision_file(
        &self,
        source: &Path,
        cache: &Path,
        quota: u64,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        ensure!(!cancel.is_cancelled(), "import cancelled");
        let dest = self.target(cache, quota).await?;
        if dest.try_exists()? {
            tokio::select! {_=cancel.cancelled()=>bail!("import cancelled"),result=self.verify(&dest)=>result?}
            return Ok(dest);
        }
        let input = self.open_weights(source).await?;
        self.copy_to_cache(input, &dest, cancel, |_| {}).await?;
        Ok(dest)
    }

    async fn copy_to_cache(
        &self,
        mut input: tokio::fs::File,
        dest: &Path,
        cancel: &CancellationToken,
        mut received: impl FnMut(u64),
    ) -> Result<()> {
        if dest.try_exists()? {
            received(self.bytes);
            tokio::select! {_=cancel.cancelled()=>bail!("import cancelled"),result=self.verify(dest)=>result?}
            return Ok(());
        }
        let temp = tempfile::NamedTempFile::new_in(dest.parent().context("invalid model cache")?)?;
        let mut output = tokio::fs::File::from_std(temp.reopen()?);
        tokio::select! {
            _ = cancel.cancelled() => bail!("import cancelled"),
            result = async {
                let mut written=0;
                let mut buffer=vec![0u8;1024*1024];
                loop{
                    let count=input.read(&mut buffer).await?;
                    if count==0 {break;}
                    written+=count as u64;
                    ensure!(written<=self.bytes,"source grew during transfer");
                    output.write_all(&buffer[..count]).await?;
                    received(written);
                }
                ensure!(written==self.bytes,"source size changed during transfer");
                output.flush().await?;
                output.sync_all().await?;
                Ok::<_,anyhow::Error>(())
            }=>result?,
        }
        drop(output);
        tokio::select! {_=cancel.cancelled()=>bail!("import cancelled"),result=self.verify(temp.path())=>result.context("Weight integrity failure. Check the SHA-256 digest or restore the original model.")?}
        ensure!(!cancel.is_cancelled(), "import cancelled");
        temp.persist_noclobber(dest)?;
        Ok(())
    }
    pub async fn provision(
        &self,
        cache: &Path,
        quota: u64,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        self.provision_with_progress(cache, quota, cancel, |_| {})
            .await
    }
    /// The callback receives actual bytes stored. The last byte begins
    /// verification. A successful return alone means the digest matched.
    pub async fn provision_with_progress(
        &self,
        cache: &Path,
        quota: u64,
        cancel: &CancellationToken,
        mut received: impl FnMut(u64),
    ) -> Result<PathBuf> {
        ensure!(!cancel.is_cancelled(), "download cancelled");
        let dest = self.target(cache, quota).await?;
        if dest.try_exists()? {
            received(self.bytes);
            tokio::select! {_=cancel.cancelled()=>bail!("download cancelled"),result=self.verify(&dest)=>result?}
            return Ok(dest);
        }
        let temp = tempfile::NamedTempFile::new_in(cache)?;
        let mut writer = tokio::fs::File::from_std(temp.reopen()?);
        ensure!(
            !self.source.starts_with("ollama:") && !self.source.starts_with("hub:"),
            "Missing imported weights. Re-import the model from its original source."
        );
        let client = reqwest::Client::builder()
            .https_only(true)
            .timeout(std::time::Duration::from_secs(1800))
            .build()?;
        let mut download = tokio::select! {
            _=cancel.cancelled()=>bail!("download cancelled"),
            response=client.get(&self.source).send()=>response.and_then(|r|r.error_for_status()).map_err(reqwest::Error::without_url)?,
        };
        ensure!(
            download
                .content_length()
                .is_none_or(|size| size == self.bytes),
            "unexpected model size"
        );
        let mut remaining = self.bytes;
        loop {
            let chunk = tokio::select! {_ = cancel.cancelled()=>bail!("download cancelled"),c=download.chunk()=>c.map_err(reqwest::Error::without_url)?};
            let Some(chunk) = chunk else { break };
            remaining = remaining
                .checked_sub(chunk.len() as u64)
                .context("unexpected model size")?;
            writer.write_all(&chunk).await?;
            received(self.bytes - remaining);
        }
        ensure!(remaining == 0, "truncated model download");
        writer.flush().await?;
        writer.sync_all().await?;
        drop(writer);
        tokio::select! {_=cancel.cancelled()=>bail!("download cancelled"),result=self.verify(temp.path())=>result?}
        ensure!(!cancel.is_cancelled(), "download cancelled");
        temp.persist_noclobber(&dest)?;
        Ok(dest)
    }
}

pub const CATALOG_KEY: &str = "73bbf571c4cc5b585ccbf9e6c406c37672591f66acdb6715fffefd7957a95963";
pub fn catalog() -> Result<Vec<Model>> {
    // The compiled catalog and pinned signer cannot change until the
    // process restarts. Callers receive their own copy after verification.
    static VERIFIED: std::sync::OnceLock<Vec<Model>> = std::sync::OnceLock::new();
    if let Some(models) = VERIFIED.get() {
        return Ok(models.clone());
    }
    let models = verify_catalog(include_bytes!("../catalog.json"), CATALOG_KEY)?;
    Ok(VERIFIED.get_or_init(|| models).clone())
}
pub mod ollama;
mod worker;
pub use worker::*;
mod monitor;
pub use monitor::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn offline_model_import_is_bounded_verified_and_idempotent() -> Result<()> {
        let root = tempfile::tempdir()?;
        let cache = root.path().join("models");
        let path = root.path().join("carried.gguf");
        let mut model = catalog()?.remove(0);
        let value = b"GGUFverified";
        model.bytes = value.len() as u64;
        model.sha256 = hex::encode(Sha256::digest(value));
        model.source.clear();
        let token = CancellationToken::new();
        tokio::fs::write(&path, b"GGUFaltered!").await?;
        assert!(
            model
                .provision_file(&path, &cache, model.bytes - 1, &token)
                .await
                .is_err()
        );
        assert!(!cache.exists());
        assert!(
            model
                .provision_file(&path, &cache, model.bytes, &token)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_dir(&cache)?.count(), 0);
        tokio::fs::write(&path, value).await?;
        #[cfg(unix)]
        {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&path, &link)?;
            assert!(
                model
                    .provision_file(&link, &cache, model.bytes, &token)
                    .await
                    .is_err()
            );
            let linked_cache = root.path().join("linked-cache");
            std::os::unix::fs::symlink(&cache, &linked_cache)?;
            assert!(
                model
                    .provision_file(&path, &linked_cache, model.bytes, &token)
                    .await
                    .is_err()
            );
        }
        let stopped = CancellationToken::new();
        stopped.cancel();
        assert!(
            model
                .provision_file(&path, &cache, model.bytes, &stopped)
                .await
                .is_err()
        );
        let dest = model
            .provision_file(&path, &cache, model.bytes, &token)
            .await?;
        assert_eq!(dest, cache.join(format!("{}.gguf", model.sha256)));
        tokio::fs::remove_file(&path).await?;
        assert_eq!(
            dest,
            model
                .provision_file(&path, &cache, model.bytes, &token)
                .await?
        );
        assert_eq!(std::fs::read_dir(&cache)?.count(), 1);
        tokio::fs::write(&dest, b"tampered").await?;
        assert!(
            model
                .provision_file(&path, &cache, model.bytes, &token)
                .await
                .is_err()
        );
        assert_eq!(tokio::fs::read(&dest).await?, b"tampered");
        Ok(())
    }

    #[tokio::test]
    async fn verify_exact_model_stream_and_refuse_links() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("model.gguf");
        let mut model = catalog()?.remove(0);
        let mut bytes = vec![3u8; 1024 * 1024 + 37];
        bytes[..4].copy_from_slice(b"GGUF");
        model.bytes = bytes.len() as u64;
        model.sha256 = hex::encode(Sha256::digest(&bytes));
        tokio::fs::write(&path, &bytes).await?;
        model.verify(&path).await?;
        #[cfg(unix)]
        {
            let link = dir.path().join("linked.gguf");
            std::os::unix::fs::symlink(&path, &link)?;
            assert!(model.verify(&link).await.is_err());
        }
        *bytes.last_mut().unwrap() ^= 1;
        tokio::fs::write(&path, &bytes).await?;
        assert!(model.verify(&path).await.is_err());
        bytes[0] = 0;
        model.sha256 = hex::encode(Sha256::digest(&bytes));
        tokio::fs::write(&path, &bytes).await?;
        assert!(model.verify(&path).await.is_err());
        Ok(())
    }
}
