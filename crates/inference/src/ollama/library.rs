//! Read Ollama's local, content-addressed store. No network client, localhost
//! service, modelfile, shell, credential lookup, or executable plugin is used.
use super::{Candidate, Entry, Prepared, gguf};
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{Dir, Mode, OFlags, open, openat};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek},
    path::Path,
};

const ONE_MIB: u64 = 1 << 20;
const MAX_ENTRIES: usize = 8192;
const MAX_MANIFESTS: usize = 512;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    layers: Vec<Layer>,
    #[serde(default)]
    media_type: String,
    digest: Option<String>,
    #[serde(default)]
    manifests: Vec<Layer>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layer {
    #[serde(default)]
    media_type: String,
    digest: String,
    #[serde(default)]
    size: u64,
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn digest_hex(key: &str) -> Result<&str> {
    key.strip_prefix("sha256:")
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .context("Invalid SHA-256 in the Ollama manifest")
}

fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK
}
fn child(parent: &File, name: &str, folder: bool) -> Result<File> {
    ensure!(
        !name.is_empty() && name != "." && name != ".." && !name.contains('/'),
        "Bad Ollama store component"
    );
    let flags = if folder {
        flags() | OFlags::DIRECTORY
    } else {
        flags()
    };
    let f = File::from(openat(parent, name, flags, Mode::empty())?);
    ensure!(
        folder || f.metadata()?.is_file(),
        "Ollama entry must be a regular file"
    );
    Ok(f)
}

fn small(file: File, limit: u64) -> Result<Vec<u8>> {
    ensure!(
        file.metadata()?.len() <= limit,
        "Ollama metadata file is too large"
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "Ollama metadata changed during inspection"
    );
    Ok(bytes)
}

fn blob(blobs: &File, key: &str) -> Result<File> {
    let hash = digest_hex(key)?;
    child(blobs,&format!("sha256-{hash}"),false)
        .context("Ollama blob is missing, unreadable or a symlink. Finish downloading the model and scan again.")
}

fn read_verified(blobs: &File, key: &str, size: Option<u64>) -> Result<Vec<u8>> {
    let bytes = small(blob(blobs, key)?, ONE_MIB)?;
    ensure!(
        size.is_none_or(|n| n == bytes.len() as u64) && sha256(&bytes) == digest_hex(key)?,
        "Ollama metadata failed its SHA-256 or size check"
    );
    Ok(bytes)
}

type Parts = [String; 5];

fn reference(parts: &Parts) -> String {
    let [_, host, namespace, model, tag] = parts;
    let host = host.replace("%3A", ":").replace("%3a", ":");
    let prefix = match (host.as_str(), namespace.as_str()) {
        ("ollama.com" | "registry.ollama.ai", "library") => String::new(),
        ("ollama.com" | "registry.ollama.ai", ns) => format!("{ns}/"),
        _ => format!("{host}/{namespace}/"),
    };
    format!("{prefix}{model}:{tag}")
}

fn collect(
    dir: &File,
    parts: &mut Vec<String>,
    paths: &mut BTreeMap<String, Parts>,
    visited: &mut usize,
) -> Result<()> {
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        *visited += 1;
        ensure!(
            *visited <= MAX_ENTRIES,
            "Too many Ollama directory entries to inspect in one scan"
        );
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if name.is_empty()
            || name.starts_with('.')
            || name.len() > 160
            || !name.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || b"_-.".contains(&b)
                    || (parts.len() == 1 && b":%".contains(&b))
            })
        {
            continue;
        }
        parts.push(name.to_owned());
        if parts.len() == 5 {
            let path = parts.clone().try_into().expect("five path components");
            // The v2 name wins when Ollama also writes a legacy manifest.
            paths.entry(reference(&path)).or_insert(path);
            ensure!(
                paths.len() <= MAX_MANIFESTS,
                "Too many Ollama tags in this library"
            );
        } else if let Ok(next) = child(dir, name, true) {
            collect(&next, parts, paths, visited)?;
        }
        parts.pop();
    }
    Ok(())
}

pub struct Library {
    directory: File,
    paths: BTreeMap<String, Parts>,
}
impl Library {
    pub fn open_at(root: &Path) -> Result<Self> {
        ensure!(
            root.is_absolute(),
            "Choose the absolute path to the Ollama models folder"
        );
        let directory=File::from(open(root,flags()|OFlags::DIRECTORY,Mode::empty())
            .context("Cannot open the Ollama models folder. Choose a readable directory containing manifests and blobs.")?);
        let mut paths = BTreeMap::new();
        let mut found = false;
        let mut visited = 0;
        for name in ["manifests-v2", "manifests"] {
            if let Ok(dir) = child(&directory, name, true) {
                found = true;
                collect(&dir, &mut vec![name.to_owned()], &mut paths, &mut visited)?;
            }
        }
        ensure!(
            found,
            "No Ollama manifests found. Select the models folder containing manifests and blobs."
        );
        Ok(Self { directory, paths })
    }

    pub fn scan(&self) -> Vec<Entry> {
        self.paths
            .iter()
            .map(|(reference, path)| {
                let inspected = self.prepare(reference, path);
                match inspected {
                    Ok(ready) => Entry::available(ready.candidate),
                    Err(error) => Entry::blocked(reference, error.to_string()),
                }
            })
            .collect()
    }

    pub fn select(&self, reference: &str) -> Result<Prepared> {
        let path = self
            .paths
            .get(reference)
            .context("Ollama tag not found. List this library and select its exact model:tag.")?;
        self.prepare(reference, path)
    }

    /// Show only the verified, reviewed tag's license files. No arbitrary blob
    /// lookup, interpretation of markup, or access to other Ollama layers.
    pub fn terms(&self, reference: &str, expected: &str) -> Result<Vec<String>> {
        let approved = self.select(reference)?.candidate;
        ensure!(
            approved.fingerprint() == expected,
            "Ollama tag or metadata changed. Scan again before reviewing the license."
        );
        let blobs = child(&self.directory, "blobs", true)?;
        let mut result = Vec::new();
        for digest in &approved.license_sha256 {
            let data = read_verified(&blobs, &format!("sha256:{digest}"), None)?;
            ensure!(
                super::license::recognize(&data)?.id() == approved.model.license,
                "Model license mismatch"
            );
            let text = String::from_utf8(data)?;
            if !result.contains(&text) {
                result.push(text);
            }
        }
        Ok(result)
    }

    fn prepare(&self, reference: &str, path: &Parts) -> Result<Prepared> {
        let mut dir = self.directory.try_clone()?;
        for name in &path[..4] {
            dir = child(&dir, name, true)?;
        }
        let blobs = child(&self.directory, "blobs", true).context(
            "Missing Ollama blobs folder. Choose a library with locally downloaded weights.",
        )?;
        let raw = match child(&dir, &path[4], false) {
            Ok(file) => small(file, ONE_MIB)?,
            Err(_) if path[0] == "manifests-v2" => {
                // Some v2 tags link to a content-addressed manifest. Do not
                // follow the link. Only its digest can address a local blob.
                let target = rustix::fs::readlinkat(&dir, &path[4], Vec::new())
                    .context("Unreadable v2 manifest")?;
                let token = target
                    .to_str()?
                    .rsplit('/')
                    .next()
                    .and_then(|name| name.strip_prefix("sha256-"))
                    .context("Invalid Ollama v2 manifest reference")?;
                read_verified(&blobs, &format!("sha256:{token}"), None)?
            }
            Err(_) => bail!("Cannot read the manifest. Legacy manifest symlinks are not accepted."),
        };
        let mut manifest: Manifest =
            serde_json::from_slice(&raw).context("Invalid Ollama manifest JSON")?;
        let mut digest = sha256(&raw);
        if let Some(reference) = manifest.digest.as_deref() {
            ensure!(
                manifest.layers.is_empty() && manifest.manifests.is_empty(),
                "Ambiguous Ollama manifest pointer"
            );
            let body = read_verified(&blobs, reference, None)?;
            digest = sha256(&body);
            manifest =
                serde_json::from_slice(&body).context("Invalid referenced Ollama manifest")?;
        }
        if !manifest.manifests.is_empty() {
            ensure!(
                manifest.layers.is_empty() && manifest.manifests.len() == 1,
                "This tag contains multiple model variants. Select a tag for one GGUF quantization."
            );
            let item = &manifest.manifests[0];
            let body = read_verified(&blobs, &item.digest, Some(item.size))?;
            digest = sha256(&body);
            manifest = serde_json::from_slice(&body).context("Invalid child manifest")?;
        }
        ensure!(
            manifest.schema_version == 2
                && manifest.digest.is_none()
                && manifest.manifests.is_empty()
                && matches!(
                    manifest.media_type.as_str(),
                    "" | "application/vnd.docker.distribution.manifest.v2+json"
                        | "application/vnd.oci.image.manifest.v1+json"
                ),
            "Unsupported Ollama manifest version. Select a local GGUF tag."
        );
        ensure!(
            manifest.layers.len() <= 256,
            "Too many layers in this Ollama tag"
        );
        let mut weights = None;
        let mut licenses = Vec::new();
        let mut terms = None;
        for layer in &manifest.layers {
            match layer
                .media_type
                .strip_prefix("application/vnd.ollama.image.")
            {
                Some("model") => ensure!(
                    weights.replace(layer).is_none(),
                    "Multiple model layers found. Choose a single-file GGUF."
                ),
                Some("license") => {
                    ensure!(licenses.len() < 16, "Too many license files on this model");
                    let bytes=read_verified(&blobs,&layer.digest,Some(layer.size)).context("Ollama license file is missing or corrupt. Restore the original license before importing.")?;
                    let id = super::license::recognize(&bytes)?;
                    ensure!(
                        terms.replace(id).is_none_or(|existing| existing == id),
                        "Conflicting model licenses in the Ollama manifest. Select a single-license tag."
                    );
                    licenses.push(digest_hex(&layer.digest)?.to_owned());
                }
                Some("projector") => bail!(
                    "This model requires a vision or audio projector. Choose a text-only tag."
                ),
                Some("adapter") => bail!(
                    "This model depends on an adapter. Choose standalone merged GGUF weights."
                ),
                Some("embed") => {
                    bail!("Embedding models cannot generate agent replies. Choose a chat model.")
                }
                Some("tensor" | "json") => bail!(
                    "This model uses separate tensor files. Choose a single GGUF quantization."
                ),
                Some("messages" | "template" | "prompt" | "params" | "system") => {}
                _ => bail!(
                    "This model needs an unsupported Ollama layer. Choose a standalone GGUF chat model."
                ),
            }
        }
        let layer = weights
            .context("No local model weights. Cloud-only tags cannot run in the native worker.")?;
        let sha = digest_hex(&layer.digest)?.to_owned();
        ensure!(
            (4..=1 << 40).contains(&layer.size),
            "Invalid Ollama model size"
        );
        let mut file = blob(&blobs, &layer.digest)?;
        ensure!(
            file.metadata()?.len() == layer.size,
            "Incomplete Ollama model. The weight size differs from the manifest."
        );
        let info = gguf::inspect(&file, layer.size)?;
        file.rewind()?;
        let candidate =
            Candidate::from_weights(reference, digest, licenses, info, sha, layer.size, terms)?;
        Ok(Prepared { candidate, file })
    }
}
