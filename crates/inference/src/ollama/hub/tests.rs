use super::*;
use serde_json::json;
const MIT: &[u8] = include_bytes!("../../../../../packaging/licenses/mistralrs-0.8.1.txt");
const APACHE: &[u8] = include_bytes!("../../../../../packaging/licenses/Apache-2.0.txt");

fn publishers() -> BTreeSet<String> {
    ["Example".into()].into()
}
fn metadata() -> Value {
    json!({"id":"Example/Release","sha":"1".repeat(40),"private":false,"disabled":false,
        "gated":false,"pipeline_tag":"text-generation","tags":["gguf","license:mit","base_model:Example/Base","base_model:quantized:Example/Base"],
        "cardData":{"license":"MIT","base_model":"Example/Base"},
        "siblings":[{"rfilename":"LICENSE","size":MIT.len()},
        {"rfilename":"run.py","size":1},
        {"rfilename":"weights.gguf","size":1048576,"lfs":{"sha256":"a".repeat(64),"size":1048576}},
        {"rfilename":"weights-Q8.gguf","size":2097152,"lfs":{"sha256":"b".repeat(64),"size":2097152}}]})
}
fn card(value: Value) -> Result<Card> {
    let card: Card = serde_json::from_value(value)?;
    card.check("Example/Release")?;
    Ok(card)
}
#[test]
fn policy_bounds_paths_origins_and_redirects() -> Result<()> {
    for url in [
        "http://huggingface.co",
        "https://user@huggingface.co",
        "https://localhost/",
        "https://huggingface.co:4444",
        "https://cas-bridge.xethub.hf.co.invalid",
    ] {
        assert!(!delivery(&Url::parse(url)?));
    }
    for repo in [
        "example/Release",
        "Other/Release",
        "Example/../weights",
        "Example/model%2Fweights",
        "Example/a?x",
        "Example//a",
    ] {
        assert!(!approved(repo, &publishers()));
    }
    for name in ["*", "localhost:1234", "../bad", "foo/bar", ""] {
        assert!(!publisher(name))
    }
    assert!(delivery(&Url::parse(
        "https://cas-bridge.xethub.hf.co/file?token=demo"
    )?));
    let mut body = metadata();
    for (k, v) in [
        ("gated", json!("auto")),
        ("private", json!(true)),
        ("disabled", json!(true)),
        ("sha", json!("main")),
        ("id", json!("Other/Release")),
    ] {
        let mut other = body.clone();
        other[k] = v;
        assert!(card(other).is_err());
    }
    body["siblings"][2]["rfilename"] = json!("WEIGHTS-Q8.GGUF");
    assert!(card(body).is_err());
    Ok(())
}

#[test]
fn exact_terms_and_declared_upstream_are_both_required() -> Result<()> {
    let data = card(metadata())?;
    let terms = data
        .declaration(&publishers())?
        .verify(&data, MIT.to_vec())?;
    assert_eq!(terms.license, ModelLicense::Mit);
    assert_eq!(terms.sha256, sha(MIT));
    assert_eq!(terms.bases, ["Example/Base"]);
    assert!(
        data.declaration(&publishers())?
            .verify(&data, APACHE.to_vec())
            .is_err()
    );
    let mut edit = MIT.to_vec();
    edit[MIT.len() - 5] = b'X';
    assert!(
        data.declaration(&publishers())?
            .verify(&data, edit)
            .is_err()
    );
    for (key, value) in [
        ("license", json!("cc-by-nc-4.0")),
        ("license", json!(["MIT", "Apache-2.0"])),
        ("base_model", json!("Example/Unknown")),
        ("base_model", json!("Other/Base")),
        ("base_model", json!(["Example/Base", "Example/Base"])),
        ("base_model", Value::Null),
        ("license_link", json!("https://invalid.test/mit")),
        ("license_name", json!("Commercial contract")),
    ] {
        let mut test = metadata();
        test["cardData"][key] = value;
        assert!(
            card(test)
                .and_then(|c| c.declaration(&publishers()))
                .is_err()
        );
    }
    for name in [
        "LICENSE-SECONDARY",
        "NOTICE",
        "licenses/restricted.md",
        "terms.txt",
        "docs/LICENSE.md",
    ] {
        let mut test = metadata();
        test["siblings"]
            .as_array_mut()
            .unwrap()
            .push(json!({"rfilename":name,"size":12}));
        assert!(card(test)?.declaration(&publishers()).is_err());
    }
    let mut test = metadata();
    test["siblings"].as_array_mut().unwrap().remove(0);
    assert!(card(test)?.declaration(&publishers()).is_err());
    Ok(())
}

#[test]
fn random_choices_only_include_single_bounded_new_weight_files() -> Result<()> {
    let data = card(metadata())?;
    let seen = BTreeSet::new();
    assert_eq!(data.select(2097152, &seen, 0)?.0, "weights.gguf");
    assert_eq!(data.select(2097152, &seen, 1)?.0, "weights-Q8.gguf");
    assert_eq!(data.select(1048576, &seen, 1)?.0, "weights.gguf");
    assert!(data.select(1048575, &seen, 1).is_err());
    assert!(data.select(1048576, &["a".repeat(64)].into(), 0).is_err());
    for name in [
        "../weights.gguf",
        "blob/evil.gguf",
        "model.py",
        "model.safetensors",
        "model.bin",
        "README",
        "mmproj-model.gguf",
        "model-00001-of-00002.gguf",
        "adapter.gguf",
        "a%00.gguf",
    ] {
        let mut test = metadata();
        test["siblings"][2]["rfilename"] = json!(name);
        assert!(card(test)?.select(1048576, &seen, 0).is_err());
    }
    let mut invalid = metadata();
    invalid["siblings"][2]["lfs"]["size"] = json!(1);
    assert!(card(invalid)?.select(1048576, &seen, 1).is_err());
    Ok(())
}

#[test]
fn unknown_tokenizer_layout_is_rejected_before_launch() -> Result<()> {
    let path = tempfile::NamedTempFile::new()?;
    let bytes = super::super::tests::fixture("qwen2", 0, 32, true);
    std::fs::write(path.path(), &bytes)?;
    let data = card(metadata())?;
    let terms = data
        .declaration(&publishers())?
        .verify(&data, MIT.to_vec())?;
    let proof = Proof {
        file: "model.gguf".into(),
        sha256: sha(&bytes),
        bytes: bytes.len() as u64,
        chain: vec![terms],
    };
    let err = Offer::examine(path.path(), proof).unwrap_err();
    assert!(err.to_string().contains("template"));
    Ok(())
}

#[tokio::test]
#[ignore = "explicit public Hub metadata check, no weights or token"]
async fn public_license_walk() -> Result<()> {
    let mut hub = Hub::new(["Qwen".into()].into(), ModelLicenses::default())?;
    let list = hub.list("Qwen", false).await?;
    ensure!(!list.is_empty(), "No compatible public cards found");
    for repo in [
        "Qwen/Qwen3-0.6B-GGUF",
        "Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF",
    ] {
        let offer = hub.inspect(repo, 768 << 20, &BTreeSet::new(), 0).await?;
        let chain = &offer.0.chain;
        ensure!(
            chain.len() >= 2 && chain.iter().all(|t| t.license == ModelLicense::Apache2),
            "Unexpected upstream chain"
        );
        println!(
            "{}  {} bytes   {} verified sources",
            offer.0.file,
            offer.0.bytes,
            chain.len()
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "explicit free public weight trial with a disposable key and CPU worker"]
async fn public_weight_sandbox() -> Result<()> {
    let Some(bin) = std::env::var_os("KITHRAIL_TRIAL_WORKER") else {
        bail!("Set KITHRAIL_TRIAL_WORKER for this opt-in check")
    };
    let mut hub = Hub::new(["Qwen".into()].into(), ModelLicenses::default())?;
    let repo = "Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF";
    let offer = hub.inspect(repo, 512 << 20, &BTreeSet::new(), 2).await?;
    let mut second = Hub::new(["Qwen".into()].into(), ModelLicenses::default())?;
    let pin = offer.proof().pin()?;
    let offer = second.reproduce(&pin, 512 << 20, &BTreeSet::new()).await?;
    assert_eq!(offer.proof().pin()?, pin);
    let mut changed = pin;
    changed.manifest_sha256 = "0".repeat(64);
    assert!(
        second
            .reproduce(&changed, 512 << 20, &BTreeSet::new())
            .await
            .is_err()
    );
    let identity = Identity::generate();
    let token = CancellationToken::new();
    let folder = tempfile::tempdir()?;
    let dir = folder.path().to_owned();
    println!(
        "Verifying {} bytes from {} pinned releases",
        offer.0.bytes,
        offer.0.chain.len()
    );
    let staged = offer
        .download(&identity, folder, 512 << 20, &token, |_| {})
        .await?;
    let model = &staged.authorized.candidate().model;
    let config = crate::WorkerConfig {
        executable: bin.into(),
        model: model.name.clone(),
        weights: staged.path.clone(),
        threads: 2,
        gpu: false,
        imported: Some(staged.authorized.clone()),
    };
    staged.proof.verify(staged.authorized.candidate())?;
    let mut altered = staged.proof.clone();
    altered.chain[0].text.push_str(" Additional terms");
    assert!(altered.verify(staged.authorized.candidate()).is_err());
    let mut worker = crate::Worker::launch(&config, &token).await?;
    let result = worker.benchmark(&token).await;
    worker.stop().await;
    let report = result?;
    println!(
        "Completed {} synthetic tasks on {}, {} passed",
        report.passed.len() + report.failed.len(),
        staged.proof.file,
        report.passed.len()
    );
    drop(staged);
    assert!(!dir.exists());
    Ok(())
}

#[tokio::test]
#[ignore = "local CPU comparison of the embedded and Kithrail-owned chat formats"]
async fn local_formatter_sandbox() -> Result<()> {
    let executable = std::env::var_os("KITHRAIL_TRIAL_WORKER").context("Specify the worker")?;
    let weights =
        PathBuf::from(std::env::var_os("KITHRAIL_TRIAL_WEIGHTS").context("Specify a signed GGUF")?);
    let model = crate::catalog()?
        .into_iter()
        .find(|m| weights.ends_with(&m.file))
        .context("Expected a signed model")?;
    let info = gguf::inspect_trial(&std::fs::File::open(&weights)?, model.bytes)?;
    let format = info
        .format
        .context("Expected a compatible local template")?;
    let config = crate::WorkerConfig {
        executable: executable.into(),
        weights,
        threads: 2,
        gpu: false,
        model: model.name.clone(),
        imported: Some(Authorized(std::sync::Arc::new(Candidate {
            model,
            architecture: info.architecture,
            built_in: true,
            formatter: Some(format),
            reference: "fixture".into(),
            manifest_sha256: "0".repeat(64),
            license_sha256: vec![],
        }))),
    };
    let token = CancellationToken::new();
    let mut worker = crate::Worker::launch(&config, &token).await?;
    let outcome = worker.benchmark(&token).await;
    worker.stop().await;
    let report = outcome?;
    assert_eq!(report.passed.len() + report.failed.len(), 4);
    println!(
        "Tested {format:?} in the isolated worker. {} of 4 correct",
        report.passed.len()
    );
    Ok(())
}
