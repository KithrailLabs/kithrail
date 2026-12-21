use super::*;
use crate::WorkerConfig;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::symlink, path::PathBuf};

fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn word(data: &mut Vec<u8>, n: u32) {
    data.extend(n.to_le_bytes());
}
fn long(data: &mut Vec<u8>, n: u64) {
    data.extend(n.to_le_bytes());
}
fn text(data: &mut Vec<u8>, s: &str) {
    long(data, s.len() as u64);
    data.extend(s.as_bytes());
}

// Structurally complete fixture for the header scanner. It cannot generate
// anything. Actual inference is covered by the opt-in isolated worker test.
pub(super) fn fixture(arch: &str, ty: u32, second: u64, template: bool) -> Vec<u8> {
    let mut data = b"GGUF".to_vec();
    word(&mut data, 3);
    long(&mut data, 2);
    long(&mut data, 8 + u64::from(template));
    for (k, v) in [
        ("general.architecture", arch),
        ("general.license", "MIT"),
        ("tokenizer.ggml.model", "gpt2"),
    ] {
        text(&mut data, k);
        word(&mut data, 8);
        text(&mut data, v);
    }
    if template {
        text(&mut data, "tokenizer.chat_template");
        word(&mut data, 8);
        text(&mut data, "{{messages}}");
    }
    for (k, v) in [
        ("block_count", 8),
        ("context_length", 16384),
        ("attention.head_count", 16),
        ("embedding_length", 256),
    ] {
        text(&mut data, &format!("{arch}.{k}"));
        word(&mut data, 4);
        word(&mut data, v);
    }
    text(&mut data, "tokenizer.ggml.tokens");
    word(&mut data, 9);
    word(&mut data, 8);
    long(&mut data, 128);
    for i in 0..128 {
        text(&mut data, &format!("token{i}"));
    }
    for (key, offset) in [("token_embd.weight", 0), ("output_norm.weight", second)] {
        text(&mut data, key);
        word(&mut data, 1);
        long(&mut data, 8);
        word(&mut data, ty);
        long(&mut data, offset);
    }
    data.resize(data.len().next_multiple_of(32) + 64, 0);
    data
}

fn layer(root: &Path, kind: &str, bytes: &[u8]) -> Result<Value> {
    fs::create_dir_all(root.join("blobs"))?;
    let digest = hash(bytes);
    fs::write(root.join(format!("blobs/sha256-{digest}")), bytes)?;
    Ok(
        json!({"digest":format!("sha256:{digest}"),"size":bytes.len(),"mediaType":format!("application/vnd.ollama.image.{kind}")}),
    )
}
fn manifest(root: &Path, tag: &str, layers: Vec<Value>) -> Result<PathBuf> {
    let path = root
        .join("manifests/registry.ollama.ai/library/private-name")
        .join(tag);
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(
        &path,
        serde_json::to_vec(&json!({"schemaVersion":2,"layers":layers}))?,
    )?;
    Ok(path)
}
const TERMS: &[u8] = include_bytes!("../../../../packaging/licenses/mistralrs-0.8.1.txt");
fn good(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let model = fixture("qwen3", 0, 32, true);
    let blob = root.join(format!("blobs/sha256-{}", hash(&model)));
    let name = manifest(
        root,
        "tag",
        vec![
            layer(root, "model", &model)?,
            layer(root, "license", TERMS)?,
            layer(root, "system", b"untrusted instructions never imported")?,
        ],
    )?;
    Ok((name, blob))
}
const TAG: &str = "private-name:tag";

#[tokio::test]
async fn selected_import_requires_license_fingerprint_and_local_signature() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (_, blob) = good(root)?;
    let lib = Library::open_at(root)?;
    let row = lib.scan().pop().unwrap();
    assert!(row.reason.is_none(), "{:?}", row.reason);
    let expected = row.expected.unwrap();
    assert!(lib.terms(TAG, "stale").is_err());
    assert_eq!(lib.terms(TAG, &expected)?[0].as_bytes(), TERMS);
    let candidate = row.candidate.unwrap();
    assert!(!candidate.built_in);
    assert_eq!(candidate.license_sha256.len(), 1);
    let model = &candidate.model;
    assert_eq!(model.context, 8192);
    assert_eq!(model.family, "Qwen3");
    assert!(!serde_json::to_string(model)?.contains("private-name"));
    let device = Identity::generate();
    let cache = root.join("cache");
    let token = CancellationToken::new();
    for (pin, license, quota) in [
        ("wrong", true, model.bytes),
        (&*expected, false, model.bytes),
        (&*expected, true, model.bytes - 1),
    ] {
        assert!(
            lib.select(TAG)?
                .import(&device, (pin, license), &cache, quota, &token, |_| {})
                .await
                .is_err()
        );
    }
    assert!(!cache.exists());
    let mut written = 0;
    let mut receipt = lib
        .select(TAG)?
        .import(
            &device,
            (&expected, true),
            &cache,
            model.bytes,
            &token,
            |n| written = n,
        )
        .await?;
    assert_eq!(written, model.bytes);
    let proof = Authorized::verify(&receipt, &device.id())?;
    let weights = cache.join(&model.file);
    assert_eq!(fs::read(&weights)?, fs::read(blob)?);
    assert_eq!(fs::read_dir(&cache)?.count(), 1);
    let config = WorkerConfig {
        executable: "/not-invoked".into(),
        weights,
        model: model.name.clone(),
        threads: 1,
        gpu: false,
        imported: Some(proof),
    };
    assert_eq!(&config.model_spec()?, model);
    let round_trip: WorkerConfig = serde_json::from_value(json!(config))?;
    assert!(round_trip.model_spec().is_err());
    assert!(Authorized::verify(&receipt, &Identity::generate().id()).is_err());
    receipt
        .value
        .candidate
        .model
        .skills
        .push("new-grant".into());
    assert!(Authorized::verify(&receipt, &device.id()).is_err());
    assert!(
        model
            .provision(&root.join("other"), model.bytes, &token)
            .await
            .unwrap_err()
            .to_string()
            .contains("Re-import")
    );
    Ok(())
}

#[tokio::test]
async fn changed_tags_corrupt_weights_and_cancellation_never_publish_a_copy() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (path, blob) = good(root)?;
    let lib = Library::open_at(root)?;
    let pin = lib.scan().pop().unwrap().expected.unwrap();
    let original = fs::read(&path)?;
    fs::write(&path, [&original[..], b" "].concat())?;
    assert!(lib.select(TAG)?.check(&pin, true).is_err());
    fs::write(path, original)?;
    let cache = root.join("cache");
    let device = Identity::generate();
    let token = CancellationToken::new();
    let copy = lib
        .select(TAG)?
        .import(&device, (&pin, true), &cache, u64::MAX, &token, |_| {
            token.cancel()
        })
        .await;
    assert!(copy.is_err());
    assert_eq!(fs::read_dir(&cache)?.count(), 0);
    let mut data = fs::read(&blob)?;
    *data.last_mut().unwrap() = 12;
    fs::write(&blob, &data)?;
    let err = lib
        .select(TAG)?
        .import(
            &device,
            (&pin, true),
            &cache,
            u64::MAX,
            &CancellationToken::new(),
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("integrity"));
    assert_eq!(fs::read_dir(&cache)?.count(), 0);
    let outside = tmp.path().join("outside.gguf");
    fs::rename(&blob, &outside)?;
    symlink(outside, &blob)?;
    assert!(lib.scan()[0].reason.as_deref().unwrap().contains("symlink"));
    Ok(())
}

#[test]
fn bad_tags_explain_their_own_problem_and_do_not_hide_valid_weights() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    good(root)?;
    for (tag, bytes) in [
        ("arch", fixture("otherarch", 0, 32, true)),
        ("overlap", fixture("qwen3", 0, 0, true)),
        ("quant", fixture("qwen3", 744, 32, true)),
        ("prompt", fixture("qwen3", 0, 32, false)),
        ("missing", fixture("qwen3", 0, 64, true)),
        ("format", b"NOPE".to_vec()),
        ("broken", b"GGUF".to_vec()),
    ] {
        manifest(root, tag, vec![layer(root, "model", &bytes)?])?;
    }
    manifest(
        root,
        "escape",
        vec![
            json!({"mediaType":"application/vnd.ollama.image.model","digest":"sha256:../../key","size":100}),
        ],
    )?;
    manifest(root, "cloud", vec![])?;
    for ty in ["projector", "adapter", "embed"] {
        manifest(root, ty, vec![layer(root, ty, ty.as_bytes())?])?;
    }
    let lib = Library::open_at(root)?;
    assert!(lib.select("../private-name:tag").is_err());
    let scan = lib.scan();
    for (tag, part) in [
        ("arch", "otherarch"),
        ("overlap", "Overlapping"),
        ("quant", "744"),
        ("prompt", "chat template"),
        ("missing", "truncated"),
        ("format", "not GGUF"),
        ("broken", "truncated"),
        ("escape", "SHA-256"),
        ("cloud", "Cloud-only"),
        ("projector", "projector"),
        ("adapter", "adapter"),
        ("embed", "Embedding"),
    ] {
        let row = scan
            .iter()
            .find(|e| e.reference == format!("private-name:{tag}"))
            .unwrap();
        assert!(
            row.expected.is_none() && row.reason.as_deref().is_some_and(|r| r.contains(part)),
            "{tag}: {:?}",
            row.reason
        );
    }
    assert_eq!(scan.iter().filter(|row| row.expected.is_some()).count(), 1);
    Ok(())
}

#[test]
fn license_layers_require_exact_local_bytes_and_gguf_sizes_are_bounded() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (_, blob) = good(root)?;
    let license = root.join(format!("blobs/sha256-{}", hash(TERMS)));
    let lib = Library::open_at(root)?;
    fs::write(&license, b"XIT fixture license")?;
    assert!(lib.scan()[0].reason.as_deref().unwrap().contains("license"));
    fs::remove_file(&license)?;
    assert!(lib.scan()[0].reason.as_deref().unwrap().contains("license"));
    fs::write(license, TERMS)?;
    let mut raw = fs::read(&blob)?;
    raw[24..32].copy_from_slice(&u64::MAX.to_le_bytes());
    fs::write(blob, raw)?;
    assert!(lib.scan()[0].reason.as_deref().unwrap().contains("length"));
    Ok(())
}

#[test]
fn missing_contradictory_or_extra_license_terms_always_block_import() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let model = layer(root, "model", &fixture("qwen3", 0, 32, true))?;
    let mit = layer(root, "license", TERMS)?;
    let apache = layer(
        root,
        "license",
        include_bytes!("../../../../packaging/licenses/Apache-2.0.txt"),
    )?;
    let extra = layer(root, "license", b"MIT for research use only")?;
    for (layers, reason) in [
        (vec![model.clone()], "No verifiable license"),
        (vec![model.clone(), apache.clone()], "conflicts"),
        (vec![model.clone(), mit.clone(), apache], "Conflicting"),
        (vec![model.clone(), mit, extra], "modified"),
    ] {
        manifest(root, "tag", layers)?;
        let row = Library::open_at(root)?.scan().pop().unwrap();
        assert!(
            row.expected.is_none() && row.reason.as_deref().unwrap().contains(reason),
            "{row:?}"
        );
    }
    Ok(())
}

#[test]
fn v2_pointers_and_local_retags_preserve_content_identity() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (legacy, _) = good(root)?;
    let raw = fs::read(&legacy)?;
    let v2 = root.join("manifests-v2/registry.ollama.ai/library/private-name");
    fs::create_dir_all(&v2)?;
    let sha = hash(&raw);
    fs::write(root.join("blobs").join(format!("sha256-{sha}")), &raw)?;
    fs::write(
        v2.join("tag"),
        serde_json::to_vec(&json!({"digest":format!("sha256:{sha}")}))?,
    )?;
    symlink(format!("../../../../blobs/sha256-{sha}"), v2.join("alias"))?;
    fs::write(legacy, b"bad legacy file")?;
    let mut entries = Library::open_at(root)?.scan();
    assert_eq!(entries.len(), 2);
    let one = entries.pop().unwrap().candidate.unwrap();
    let other = entries.pop().unwrap().candidate.unwrap();
    assert_eq!(one.model, other.model);
    assert_ne!(one.fingerprint(), other.fingerprint());
    Ok(())
}

#[tokio::test]
#[ignore = "Requires the real Ollama store fixture and the sandboxed Rust worker"]
async fn real_ollama_weights_run_without_the_ollama_service() -> Result<()> {
    let root = PathBuf::from(std::env::var("KITHRAIL_TEST_OLLAMA")?);
    let tag = std::env::var("KITHRAIL_TEST_TAG")?;
    let temporary = tempfile::tempdir()?;
    let key = Identity::generate();
    let library = Library::open_at(&root)?;
    let selected = library.select(&tag)?;
    let pin = selected.candidate.fingerprint();
    let token = CancellationToken::new();
    let bytes = selected.candidate.model.bytes;
    let receipt = selected
        .import(&key, (&pin, true), temporary.path(), bytes, &token, |_| {})
        .await?;
    let proof = Authorized::verify(&receipt, &key.id())?;
    let model = &proof.candidate().model;
    assert!(!receipt.value.candidate.built_in);
    let config = WorkerConfig {
        executable: std::env::var("KITHRAIL_WORKER")?.into(),
        weights: temporary.path().join(&model.file),
        model: model.name.clone(),
        threads: 3,
        gpu: false,
        imported: Some(proof),
    };
    let mut worker = crate::Worker::launch(&config, &token).await?;
    let response=worker.generate(&crate::Prompt{
        prompt:"Give the status ready".into(),system:"Return only JSON".into(),max_tokens:32,
        schema:Some(json!({"type":"object","properties":{"status":{"type":"string","enum":["ready"]}},"required":["status"],"additionalProperties":false}))
    },&token).await?;
    worker.stop().await;
    assert_eq!(
        serde_json::from_str::<Value>(&response.text)?,
        json!({"status":"ready"})
    );
    Ok(())
}
