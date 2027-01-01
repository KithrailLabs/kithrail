use super::*;

#[test]
fn four_word_labels_have_distinct_pronounceable_choices() {
    let mut seen = std::collections::BTreeSet::new();
    for word in NAME_WORDS.iter().flatten() {
        assert!(word.len() <= 12 && word.bytes().all(|b| b.is_ascii_alphabetic()));
        assert!(seen.insert(word.to_ascii_lowercase()));
    }
    assert_eq!(seen.len(), 256);
}

fn sample(who: &Identity) -> Inventory {
    Inventory {
        architecture: "aarch64".into(),
        vendor: "vendor".into(),
        model: "chip".into(),
        physical: Some(8),
        logical: 8,
        ram_mib: 32768,
        graphics: Some(vec![Accelerator {
            vendor: "vendor".into(),
            model: "gpu".into(),
            memory_mib: Some(24576),
        }]),
        system_seal: Some(who.local_commitment("host/product/v1", &"private-test-machine")),
        interface_seal: Some(who.local_commitment("host/adapters/v1", &"private-test-adapter")),
        volume_seal: None,
    }
}

#[test]
fn names_survive_restarts_and_hardware_signals_are_private() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let who = Identity::generate();
    let observed = sample(&who);
    let other = sample(&Identity::generate());
    assert_ne!(observed.system_seal, other.system_seal);
    assert_ne!(observed.interface_seal, other.interface_seal);
    let path = dir.path().join("profile");
    let db = Store::open(&path, who.clone())?;
    let first = reconcile(&db, None, observed.clone(), 10)?;
    assert_eq!(first.name.split_whitespace().count(), 4);
    assert_eq!(first.name, four_words(&who.id()));
    let export = first.status().to_string();
    assert!(!export.contains("private-test-"));
    assert!(!export.contains(observed.system_seal.as_deref().unwrap()));
    assert!(!export.contains(observed.interface_seal.as_deref().unwrap()));
    assert!(!serde_json::to_string(&first)?.contains("private-test-"));
    drop(db);
    let restored = Store::open(&path, who)?;
    let second = reconcile(&restored, restored.local(KEY)?, observed, 20)?;
    assert_eq!(second.status(), first.status());
    Ok(())
}

#[test]
fn ordinary_upgrades_refresh_benchmarks_and_only_accelerator_changes_rotate_gpu_work() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("profile"), Identity::generate())?;
    let mut facts = sample(db.identity());
    let prior = reconcile(&db, None, facts.clone(), 0)?;
    for key in [
        "benchmark/one",
        "idle-benchmarks/v1",
        "private-rewards/session/v1",
        "account-authorization/alias",
    ] {
        db.set_local(key, &"previous")?;
    }
    facts.ram_mib *= 2;
    facts.interface_seal = None;
    facts.physical = Some(6);
    facts.graphics.as_mut().unwrap()[0].memory_mib = Some(44032);
    facts.volume_seal = Some(digest(&id()));
    let upgraded = reconcile(&db, Some(prior.clone()), facts.clone(), 10)?;
    assert_eq!(prior.name, upgraded.name);
    assert_eq!(prior.node(), upgraded.node());
    assert_eq!(prior.accelerator(), upgraded.accelerator());
    assert!(!upgraded.review_required());
    for key in ["benchmark/one", "idle-benchmarks/v1"] {
        assert!(db.local::<String>(key)?.is_none());
    }
    for key in ["private-rewards/session/v1", "account-authorization/alias"] {
        assert_eq!(db.local::<String>(key)?.as_deref(), Some("previous"));
    }
    facts.graphics.as_mut().unwrap()[0].model = "different gpu".into();
    let gpu = reconcile(&db, Some(upgraded), facts, 20)?;
    assert_eq!(gpu.node(), prior.node());
    assert_ne!(gpu.accelerator(), prior.accelerator());
    assert!(!gpu.review_required());
    Ok(())
}

#[tokio::test]
async fn host_replacement_quarantines_work_without_erasing_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("profile"), Identity::generate())?;
    let mut facts = sample(db.identity());
    let prior = reconcile(&db, None, facts.clone(), 0)?;
    let grants = [
        "settings",
        "model-trials/grants/v1",
        "private-supervision/grants/v1",
        "private-study/live/example",
        "private-study/preview/example",
        "private-workforce/v1",
        "private-rewards/session/v1",
        "account-authorization/stale",
        "limits/stale",
        "intake/stale",
    ];
    for key in grants {
        db.set_local(key, &"obsolete")?;
    }
    db.set_local("private-rewards/admission/v1/existing", &"earned work")?;
    facts.system_seal = Some(digest(&id()));
    let replaced = reconcile(&db, Some(prior.clone()), facts, 10)?;
    assert_ne!(replaced.node(), prior.node());
    assert_ne!(replaced.accelerator(), prior.accelerator());
    assert!(replaced.review_required());
    assert!(!prior.matches(&db)?);
    for key in grants {
        assert!(db.local::<String>(key)?.is_none());
    }
    assert_eq!(
        db.local::<String>("private-rewards/admission/v1/existing")?
            .as_deref(),
        Some("earned work")
    );
    let rt = Runtime::new_prepared(db, dir.path().to_path_buf(), None, replaced)?;
    assert!(rt.configure(Settings::default()).is_err());
    assert!(
        rt.control(Control::Rewards {
            request: RewardRequest::Enable
        })
        .await
        .is_err()
    );
    assert!(
        rt.update_machine(prior.status()["expected"].as_str().unwrap(), None)
            .is_err()
    );
    let report = rt.control(Control::Machine).await?;
    let token = report["expected"].as_str().unwrap();
    assert!(rt.update_machine(token, Some(false)).is_err());
    let cleared = rt
        .control(Control::ConfirmMachine {
            expected: token.to_owned(),
        })
        .await?;
    assert_eq!(cleared["review_required"], false);
    assert!(rt.update_machine(token, None).is_err());
    assert_eq!(rt.reward_status()?["state"], "unanswered");
    assert!(rt.settings().projects.is_empty());
    assert!(!rt.settings().contribution.enabled);
    Ok(())
}
