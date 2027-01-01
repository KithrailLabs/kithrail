use super::*;
use crate::FleetRequest as R;

fn approval(key: &SigningKey, address: &str, view: &Value) -> Result<R> {
    let receipt = kithrail_fleet::authorize(
        view["pending"].as_str().context("missing request")?,
        now(),
        CHAIN,
        hex::decode(&address[2..])?.try_into().unwrap(),
        &[37; 32],
        |digest| {
            let (s, id) = key.sign_prehash_recoverable(digest);
            Ok((s.to_bytes().into(), id.is_y_odd()))
        },
    )
    .map_err(anyhow::Error::msg)?;
    Ok(R::Enable {
        receipt,
        address: address.into(),
        chain_id: CHAIN,
    })
}

#[test]
fn fleet_is_separate_from_rewards_and_recovery_and_silent_offline() -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let rt = runtime(&home, &who)?;
    let mut changes = rt.fleet_changes();
    let off = rt.fleet(R::Status {})?;
    assert!(off["pending"].is_null() && off["enabled"] == false);
    assert!(rt.fleet(R::Prepare {}).is_err());
    let (key, owner) = wallet();
    rt.rewards(RewardRequest::Enable)?;
    accept(&rt, &approve(&key, request(&rt, &owner)?)?)?;
    assert!(!rt.fleet_ready());
    let view = rt.fleet(R::Prepare {})?;
    assert!(changes.has_changed()?);
    changes.borrow_and_update();
    let (other, wrong) = wallet();
    assert!(rt.fleet(approval(&other, &wrong, &view)?).is_err());
    assert!(!changes.has_changed()?);
    let ready = rt.fleet(approval(&key, &owner, &view)?)?;
    assert!(changes.has_changed()?);
    assert_eq!(ready["enabled"], true);
    assert_eq!(ready["direct"], false);
    assert_eq!(ready["nodes"].as_array().unwrap().len(), 1);
    assert_ne!(ready["local_id"], who.id());
    assert!(!rt.fleet_ready());
    assert!(rt.fleet_publish().is_err() && rt.fleet_receive("abc").is_err());
    for secret in [
        &owner,
        "permit",
        "signature",
        "commitment",
        "recipient",
        "nonce",
        "proof",
    ] {
        assert!(!ready.to_string().contains(secret));
    }
    assert!(rt.fleet(approval(&key, &owner, &view)?).is_err());
    let copy = home.path().join("recovery");
    rt.db.backup(&copy)?;
    let backup = Store::open_backup(&copy, who.clone())?;
    backup.prepare_restore()?;
    assert!(backup.local::<Value>("private-workforce/v1")?.is_none());
    drop(backup);
    drop(rt);
    let rt = runtime(&home, &who)?;
    assert_eq!(rt.fleet(R::Status {})?["enabled"], true);
    rt.rewards(RewardRequest::Revoke)?;
    assert_eq!(rt.fleet(R::Status {})?["enabled"], false);
    let pending = rt.fleet(R::Prepare {})?;
    rt.fleet(approval(&key, &owner, &pending)?)?;
    assert_eq!(rt.reward_status()?["state"], "enabled");
    accept(&rt, &approve(&other, request(&rt, &wrong)?)?)?;
    assert_eq!(rt.fleet(R::Status {})?["enabled"], false);
    let pending = rt.fleet(R::Prepare {})?;
    rt.rewards(RewardRequest::Disable)?;
    assert!(rt.fleet(approval(&other, &wrong, &pending)?).is_err());
    assert!(!rt.settings().contribution.enabled);
    Ok(())
}

#[test]
fn fleet_uses_real_active_profiles_deduplicates_and_forgets_retired_agents() -> Result<()> {
    let home = tempfile::tempdir()?;
    let rt = runtime(&home, &Identity::generate())?;
    let spec = ProjectSpec::observe("Private example", "Never export this objective.");
    let a = rt.db.create(spec.clone())?;
    let b = rt.db.create(spec.clone())?;
    let mut binding = crate::tests::local(&a, &["draft", "review"]);
    binding.projects.insert(b.clone());
    rt.configure(Settings {
        projects: [a.clone(), b.clone()]
            .into_iter()
            .map(|p| (p, Assignment::new(spec.clone())))
            .collect(),
        bindings: Map::from([(binding.id.clone(), binding)]),
        ..Settings::default()
    })?;
    let settings = rt.settings();
    let binding = settings.projects[&a].scoped(&settings.bindings["local"]);
    let profile = prompts::connection_profile(&prompts::sample_profile("Testing").to_string())?;
    let agent = prompts::agent(&binding, &rt.db.identity().id(), profile)?;
    for project in [&a, &b] {
        rt.event(
            project,
            Action::Profile {
                agent: agent.clone(),
            },
        )?;
    }
    rt.rewards(RewardRequest::Enable)?;
    let (key, owner) = wallet();
    let pending = rt.fleet(R::Prepare {})?;
    let active = rt.fleet(approval(&key, &owner, &pending)?)?;
    let visible = &active["nodes"][0]["agents"];
    assert_eq!(visible.as_array().unwrap().len(), 1);
    assert_eq!(visible[0]["name"], agent.profile.name);
    for private in [
        "Private example",
        "Never export",
        &agent.model,
        &agent.id(),
        &a,
        &b,
    ] {
        assert!(!active.to_string().contains(private));
    }
    use crate::LifecycleAction::*;
    let control =
        |action, expected: Option<&str>| rt.agent_control(&a, &agent.id(), action, expected);
    let current = control(Inspect, None)?;
    let paused = control(Pause, current["expected"].as_str())?;
    assert_eq!(
        rt.fleet(R::Status {})?["nodes"][0]["agents"][0]["state"],
        "paused"
    );
    control(Retire, paused["expected"].as_str())?;
    assert_eq!(rt.fleet(R::Status {})?["nodes"][0]["agents"], json!([]));
    rt.fleet(R::Disable {})?;
    assert_eq!(rt.reward_status()?["state"], "enabled");
    Ok(())
}

#[test]
fn fleet_control_rejects_untagged_and_overbroad_actions() {
    for request in [
        json!({"action":"grant"}),
        json!({"action":"status","extra":0}),
        json!({"action":"prepare","project":"a"}),
        json!({"action":"disable","remove":true}),
        json!({"action":"enable","receipt":"missing account"}),
    ] {
        assert!(
            serde_json::from_value::<Control>(json!({"op":"fleet","request":request})).is_err()
        );
    }
}
