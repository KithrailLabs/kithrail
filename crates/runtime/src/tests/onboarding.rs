use super::*;

#[test]
fn onboarding_asks_for_a_free_name_with_connection_context_only() -> Result<()> {
    let node = Identity::generate().id();
    let project = id();
    let binding = local(&project, &["draft"]);
    let request = prompts::onboard(&binding, &node);
    for field in ["first_name", "last_name"] {
        assert_eq!(
            request.schema.as_ref().unwrap()["properties"][field],
            json!({"type":"string","minLength":2,"maxLength":36})
        );
    }
    let data: Value = serde_json::from_str(&request.prompt)?;
    assert_eq!(data["provider"], binding.endpoint.kind());
    assert_eq!(data["model"], binding.model);
    assert_eq!(data["device"]["os"], std::env::consts::OS);
    assert_eq!(data["device"]["architecture"], std::env::consts::ARCH);
    assert_eq!(data["device"]["hint"].as_str().unwrap().len(), 8);
    for private in [&node, &project] {
        assert!(!request.prompt.contains(private));
    }
    let mut other = binding.clone();
    other.id = id();
    other.projects = [id()].into();
    if let Endpoint::Local { worker } = &mut other.endpoint {
        worker.executable = id().into();
        worker.weights = id().into();
    }
    assert_eq!(prompts::onboard(&other, &node).prompt, request.prompt);
    fn context(b: &Binding, n: &str) -> Result<Value> {
        Ok(serde_json::from_str(&prompts::onboard(b, n).prompt)?)
    }
    let hint = &data["device"]["hint"];
    assert_ne!(
        &context(&binding, &Identity::generate().id())?["device"]["hint"],
        hint
    );
    other.model = id();
    assert_ne!(&context(&other, &node)?["device"]["hint"], hint);
    other = binding;
    other.endpoint = Endpoint::Claude;
    let remote = context(&other, &node)?;
    assert_eq!(remote["provider"], "claude");
    assert_ne!(&remote["device"]["hint"], hint);
    Ok(())
}

#[tokio::test]
async fn model_choice_survives_restart_and_follows_the_agent_across_projects() -> Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("db");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let first = db.create(project())?;
    let second = db.create(project())?;
    let mut binding = local(&first, &["draft"]);
    binding.projects.insert(second.clone());
    let agent = workflow::identity(&who.id(), &binding);
    let key = workflow::profile_key(&agent);
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    rt.state.lock().health = Health {
        total_mib: 16384,
        free_mib: 8192,
        ..Default::default()
    };
    rt.configure(Settings {
        bindings: Map::from([(binding.id.clone(), binding.clone())]),
        projects: Map::from([
            (first.clone(), Assignment::new(project())),
            (second.clone(), Assignment::new(project())),
        ]),
        contribution: enabled(),
        ..Default::default()
    })?;
    let connection = |db: &Store, p: &str, name: String| -> Result<Job> {
        let v = db.view(p)?;
        Ok(Job {
            key: format!("{p}/connect/local"),
            agent: Some(agent.clone()),
            project: p.into(),
            task: None,
            spec: digest(&v.spec),
            epoch: v.epoch,
            start: now(),
            op: Operation::Connect,
            provider: Some(Arc::new(Scripted {
                binding: binding.clone(),
                name,
            })),
            token: CancellationToken::new(),
        })
    };
    let mut wrong = connection(&db, &first, id())?;
    wrong.agent = Some(id());
    assert!(rt.perform(&wrong).await.is_err());
    assert!(db.generation_stats(&first)?.is_empty());
    for invalid in [
        "  ".into(),
        "a\nb".into(),
        "\u{202e}x".into(),
        "雲".repeat(25),
    ] {
        assert!(
            rt.perform(&connection(&db, &first, invalid)?)
                .await
                .is_err()
        );
        assert!(db.local::<Profile>(&key)?.is_none());
        assert!(db.view(&first)?.agents.is_empty());
    }
    let chosen = "雲-Lin";
    rt.perform(&connection(&db, &first, format!("  {chosen}  "))?)
        .await?;
    let profile = db.view(&first)?.agents[&agent].profile.clone();
    assert_eq!(profile.name, format!("{chosen} Fixture"));
    assert_eq!(db.local::<Profile>(&key)?, Some(profile.clone()));
    drop(rt);
    drop(db);

    let db = Store::open(&path, who)?;
    let rt = Runtime::new(db.clone(), home.path().into(), None)?;
    rt.state.lock().health = Health {
        total_mib: 16384,
        free_mib: 8192,
        ..Default::default()
    };
    // The next provider answer would be invalid if we asked a second time.
    rt.perform(&connection(&db, &second, String::new())?)
        .await?;
    assert_eq!(db.view(&second)?.agents[&agent].profile, profile);
    assert!(db.generation_stats(&second)?.is_empty());

    // A dashboard edit or direct request must not reduce a valid name to
    // initials, a single word, or a line of unsafe display text.
    for bad in ["Single", "T P", "First\nLast", "First \u{202e}Name"] {
        let mut edited = profile.clone();
        edited.name = bad.into();
        assert!(
            rt.control(Control::Profile {
                project: first.clone(),
                agent: agent.clone(),
                profile: edited
            })
            .await
            .is_err()
        );
    }
    assert_eq!(db.local::<Profile>(&key)?, Some(profile.clone()));
    assert_eq!(db.view(&first)?.agents[&agent].profile, profile);

    // Replay an older event without changing its signature rules. An
    // incomplete cached identity requires a name-only request. A failed
    // answer cannot overwrite the portrait or make the agent dispatchable.
    let mut legacy = db.view(&first)?.agents[&agent].clone();
    legacy.profile.name = "First".into();
    legacy.profile.avatar.hair = 4;
    db.set_local(&key, &legacy.profile)?;
    for project in [&first, &second] {
        db.append(
            project,
            Action::Profile {
                agent: legacy.clone(),
            },
        )?;
    }
    assert!(
        workflow::registered(
            &db.view(&first)?,
            &rt.settings().projects[&first],
            &binding,
            &agent
        )
        .is_none()
    );
    assert!(
        rt.perform(&connection(&db, &first, "A".into())?)
            .await
            .is_err()
    );
    assert_eq!(db.local::<Profile>(&key)?, Some(legacy.profile.clone()));
    rt.perform(&connection(&db, &first, "Updated".into())?)
        .await?;
    let mut expected = legacy.profile;
    expected.name = "Updated Fixture".into();
    assert_eq!(db.view(&first)?.agents[&agent].profile, expected);
    assert_eq!(db.local::<Profile>(&key)?, Some(expected.clone()));
    rt.perform(&connection(&db, &second, String::new())?)
        .await?;
    assert_eq!(db.view(&second)?.agents[&agent].profile, expected);
    assert!(db.generation_stats(&second)?.is_empty());
    Ok(())
}

fn remote_model(project: &str, account: &str, skills: &[&str]) -> Binding {
    let mut b = local(project, skills);
    b.id = id();
    b.model = id();
    b.endpoint = Endpoint::Claude;
    b.family = "test".into();
    b.payment = Payment::HardCap {
        account: account.into(),
        non_reloading: true,
        ceiling_micros: 1000,
        calls_per_statement: 6,
        expires: now() + 3600,
    };
    b
}

#[test]
fn ready_work_precedes_more_calls_for_duplicate_roles_on_one_account() -> Result<()> {
    use DispatchRank::{Connect, ExpandRoster, RetryConnection};
    let node = Identity::generate().id();
    let project = id();
    let plan = remote_model(&project, "desk", &["plan"]);
    let all = remote_model(&project, "desk", &["plan", "review"]);
    let other = remote_model(&project, "second", &["plan"]);
    let profile = Profile {
        personality: None,
        name: "Fixture Worker".into(),
        presentation: "neutral".into(),
        avatar: Avatar::default(),
    };
    let mut roster = workflow::Roster::default();
    let next = |roster: &workflow::Roster<'_>, binding: &Binding| {
        roster.rank(binding, &workflow::identity(&node, binding), false, Connect)
    };
    assert_eq!(next(&roster, &all), Connect);
    roster.ready(&plan, &prompts::agent(&plan, &node, profile.clone())?);
    for _ in 0..24 {
        assert_eq!(
            next(&roster, &remote_model(&project, "desk", &["plan"])),
            ExpandRoster
        );
    }
    assert_eq!(next(&roster, &other), Connect);
    assert_eq!(next(&roster, &local(&project, &["plan"])), Connect);
    // A missing project role still deserves a connection.
    assert_eq!(next(&roster, &all), Connect);
    let mut scope = Assignment::new(super::project());
    scope
        .grants
        .insert(all.id.clone(), ["plan".to_owned()].into());
    assert_eq!(next(&roster, &scope.scoped(&all)), ExpandRoster);
    roster.ready(&all, &prompts::agent(&all, &node, profile)?);
    assert_eq!(next(&roster, &all), ExpandRoster);
    assert_eq!(roster.rank(&all, "next", true, Connect), Connect);
    assert_eq!(
        roster.rank(&all, "next", false, RetryConnection),
        RetryConnection
    );
    Ok(())
}

#[test]
fn metered_siblings_wait_before_starting_an_attempt_across_projects() {
    let mut rules = enabled();
    rules.provider_slots.claude = 2;
    let first = remote_model("a", "shared", &["plan"]);
    let second = remote_model("b", "shared", &["implement"]);
    let other = remote_model("b", "second", &["implement"]);
    let job = Job {
        key: id(),
        project: "a".into(),
        agent: Some(id()),
        task: None,
        spec: id(),
        epoch: 0,
        start: now(),
        op: Operation::Connect,
        token: CancellationToken::new(),
        provider: Some(Arc::new(Scripted {
            binding: first,
            name: id(),
        })),
    };
    let running = Map::from([(job.key.clone(), job.clone())]);
    assert_eq!(
        workflow::binding_hold(&running, &rules, &second),
        Some("Metered account in use")
    );
    assert!(workflow::binding_hold(&running, &rules, &other).is_none());
    job.token.cancel();
    assert!(workflow::binding_hold(&running, &rules, &second).is_some());
    assert!(workflow::binding_hold(&Map::new(), &rules, &second).is_none());
}

#[test]
fn an_unfilled_review_only_promotes_an_independent_new_model() -> Result<()> {
    use DispatchRank::{Connect, ExpandRoster};
    let node = Identity::generate().id();
    let mut b = remote_model("p", "desk", &["review"]);
    let agent = prompts::agent(
        &b,
        &node,
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    let vote = |id: &str| {
        json!({"reviewer":id, "family":"test", "weight":1000,
        "approve":true, "blocking":false, "evidence":"tests"})
    };
    let c: Candidate = serde_json::from_value(json!({"id":"c", "attempt":"a", "task":"t",
        "round":1, "spec":"s", "epoch":1, "artifact":"art", "changes":[], "authors":["author"],
        "risk":Risk::High, "created":1, "checks":[], "weights":{}, "reviews":{"a":vote("a"), "b":vote("b")},
        "permit":false, "staged":{}, "receipts":[], "published":false, "reopened":false}))?;
    let mut roster = workflow::Roster::default();
    roster.ready(&b, &agent);
    roster.need_reviewer(&c);
    assert_eq!(roster.rank(&b, "third", false, Connect), ExpandRoster);
    b.family = "another".into();
    assert_eq!(roster.rank(&b, "author", false, Connect), ExpandRoster);
    assert_eq!(roster.rank(&b, "a", false, Connect), ExpandRoster);
    assert_eq!(roster.rank(&b, "third", false, Connect), Connect);
    Ok(())
}
