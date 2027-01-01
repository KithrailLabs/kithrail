use super::*;
use crate::tests::local;
use kithrail_providers::Payment;

fn config(p: &str, spec: &ProjectSpec) -> Settings {
    let b = local(p, &["review", "draft"]);
    Settings {
        bindings: Map::from([(b.id.clone(), b)]),
        projects: Map::from([(p.to_owned(), Assignment::new(spec.clone()))]),
        ..Default::default()
    }
}

fn enroll(rt: &Runtime, p: &str, settings: Settings) -> Result<Agent> {
    rt.configure(settings)?;
    let b = rt.settings().bindings["local"].clone();
    let profile = prompts::connection_profile(&prompts::sample_profile("Testing").to_string())?;
    let a = prompts::agent(&b, &rt.db.identity().id(), profile)?;
    rt.event(p, Action::Profile { agent: a.clone() })?;
    Ok(a)
}

#[test]
fn pause_resume_retire_and_recreate_propagate_without_reusing_identities() -> Result<()> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("profile"), Identity::generate())?;
    let spec = ProjectSpec::observe("Document", "Discuss a draft");
    let p = db.create(spec.clone())?;
    let other = db.create(spec.clone())?;
    let rt = Runtime::new(db.clone(), home.path().to_path_buf(), None)?;
    let original = config(&p, &spec);
    let agent = enroll(&rt, &p, original.clone())?;
    let old = agent.id();
    rt.event(
        &other,
        Action::Profile {
            agent: agent.clone(),
        },
    )?;
    assert_eq!(
        old,
        Agent::identity(&agent.node, &agent.provider, &agent.model)
    );
    assert!(
        !serde_json::to_value(&agent)?
            .as_object()
            .unwrap()
            .contains_key("generation")
    );
    let control = |action, expected: Option<&str>| rt.agent_control(&p, &old, action, expected);
    let connected = control(LifecycleAction::Inspect, None)?;
    assert_eq!(connected["state"], "connected");
    assert!(control(LifecycleAction::Retire, None).is_err());
    let paused = control(LifecycleAction::Pause, connected["expected"].as_str())?;
    assert_eq!(paused["state"], "paused");
    assert!(rt.state.lock().adapters.is_empty());
    assert!(control(LifecycleAction::Retire, connected["expected"].as_str()).is_err());
    let resumed = control(LifecycleAction::Resume, paused["expected"].as_str())?;
    assert_eq!(resumed["state"], "connected");
    assert_eq!(resumed["id"], old);
    let retired = control(LifecycleAction::Retire, resumed["expected"].as_str())?;
    assert_eq!(retired["state"], "retired");
    assert!(control(LifecycleAction::Resume, retired["expected"].as_str()).is_err());
    assert!(rt.settings().bindings.is_empty());
    for project in [&p, &other] {
        let v = db.view(project)?;
        assert!(v.retired_agents.contains_key(&old));
        assert!(v.agents[&old].capabilities.is_empty());
        assert_eq!(v.agents[&old].profile, agent.profile);
        assert!(
            rt.event(
                project,
                Action::Profile {
                    agent: agent.clone()
                }
            )
            .is_err()
        );
    }
    // Even restoring stale grants cannot automatically recreate the worker.
    db.set_local("settings", &original)?;
    drop(rt);
    let restored = Runtime::new(db.clone(), home.path().to_path_buf(), None)?;
    assert!(restored.settings().bindings.is_empty());
    let replacement = enroll(&restored, &p, original)?;
    assert_ne!(replacement.id(), old);
    assert!(replacement.generation.is_some());
    let v = db.view(&p)?;
    assert_eq!(v.agents.len(), 2);
    let stats = kithrail_scheduler::experience(&v, &replacement, None);
    assert_eq!(stats.personal.attempts, 0);
    assert_eq!(stats.personal.reviews, 0);
    drop(restored);
    let restarted = Runtime::new(db, home.path().to_path_buf(), None)?;
    assert_eq!(
        workflow::identity(&replacement.node, &restarted.settings().bindings["local"]),
        replacement.id()
    );
    Ok(())
}

#[test]
fn aliases_are_private_rotation_is_stable_and_replacements_get_fresh_generations() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let who = Identity::generate();
    let db = Store::open(dir.path().join("profile"), who.clone())?;
    let host = Runtime::prepare_machine(&db)?;
    let mut registry = Registry::default();
    let mut b = local("test", &["draft"]);
    b.endpoint = Endpoint::Codex {
        executable: dir.path().join("unused"),
        home: dir.path().join("private-test"),
    };
    b.model = "model-revision-1".to_owned();
    let account = |alias: &str| Payment::Included {
        account: alias.to_owned(),
        overages_disabled: true,
        expires: now() + 3600,
    };
    b.payment = account("first-account");
    registry.install(&who, &host, &mut b)?;
    let first = workflow::identity(&who.id(), &b);
    b.context *= 2;
    b.generation = Some(digest(&"forged"));
    registry.install(&who, &host, &mut b)?;
    assert_eq!(first, workflow::identity(&who.id(), &b));
    b.payment = account("second-account");
    registry.install(&who, &host, &mut b)?;
    let second = workflow::identity(&who.id(), &b);
    assert_ne!(first, second);
    assert!(registry.retired(&first));
    b.payment = account("first-account");
    registry.install(&who, &host, &mut b)?;
    let third = workflow::identity(&who.id(), &b);
    assert_ne!(first, third);
    assert_ne!(second, third);
    assert!(registry.retired(&second));
    registry.revoke_account(&who, "first-account");
    assert!(registry.retired(&third));
    registry.install(&who, &host, &mut b)?;
    assert_ne!(third, workflow::identity(&who.id(), &b));
    let serialized = serde_json::to_string(&registry)?;
    for private in [
        "first-account",
        "second-account",
        "private-test",
        "model-revision-1",
    ] {
        assert!(!serialized.contains(private));
    }
    let prior = workflow::identity(&who.id(), &b);
    b.model = "model-revision-2".to_owned();
    registry.install(&who, &host, &mut b)?;
    assert_ne!(prior, workflow::identity(&who.id(), &b));
    Ok(())
}

#[test]
fn foreign_device_cannot_retire_a_profile_or_claim_its_identity() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let owner = Store::open(dir.path().join("a"), Identity::generate())?;
    let peer = Store::open(dir.path().join("b"), Identity::generate())?;
    let p = owner.create(ProjectSpec::observe("Document", "Discuss a draft"))?;
    let invite = owner.invite(
        &p,
        Grant {
            device: peer.identity().device(),
            role: Role::Executor,
            expires: 0,
            trusted: true,
        },
        600,
    )?;
    peer.join(&owner.identity().id(), &invite)?;
    let worker = local(&p, &["review"]);
    let profile = prompts::connection_profile(&prompts::sample_profile("Testing").to_string())?;
    let agent = prompts::agent(&worker, &owner.identity().id(), profile)?;
    owner.append(
        &p,
        Action::Profile {
            agent: agent.clone(),
        },
    )?;
    peer.ingest(&p, &owner.records(&p, &owner.record_ids(&p)?)?)?;
    assert!(
        peer.append(&p, Action::RetireAgent { agent: agent.id() })
            .is_err()
    );
    assert!(
        peer.append(
            &p,
            Action::Profile {
                agent: agent.clone()
            }
        )
        .is_err()
    );
    owner.append(&p, Action::RetireAgent { agent: agent.id() })?;
    peer.ingest(&p, &owner.records(&p, &owner.record_ids(&p)?)?)?;
    assert_eq!(
        owner.view(&p)?.retired_agents,
        peer.view(&p)?.retired_agents
    );
    Ok(())
}
