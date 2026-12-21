use super::*;
use async_trait::async_trait;
use kithrail_identity::Identity;
use kithrail_providers::{AvailableModel, CodexStatus, Stream};

const ACCOUNT: &str = "codex-included";

fn catalog() -> Catalog {
    Catalog {
        provider: "codex".into(),
        models: (1..=3)
            .map(|i| AvailableModel {
                id: format!("fixture-v{i}"),
                context: 16384,
                images: i != 2,
            })
            .collect(),
        limits: Some(CodexStatus {
            authenticated: true,
            included: true,
            primary: Some(10),
            secondary: Some(20),
            ..Default::default()
        }),
    }
}

fn terms() -> Payment {
    Payment::Included {
        account: ACCOUNT.into(),
        overages_disabled: true,
        expires: now() + 3600,
    }
}

fn view() -> View {
    let mut spec = ProjectSpec::observe("Exercise", "Scope each model");
    spec.allowed_providers.insert("codex".into());
    View {
        project: "exercise".into(),
        spec,
        ..Default::default()
    }
}

fn selection(config: &Settings, v: &View, list: &Catalog) -> Result<ProviderSetup> {
    let source = Source {
        provider: "codex".into(),
        account: ACCOUNT.into(),
    };
    let offer = Offer::new(config, &source, list, None)?;
    Ok(ProviderSetup {
        source,
        screenshots: false,
        model: String::new(),
        skills: ["plan".into()].into(),
        approved_catalog: Some(offer.fingerprint),
        approved_spec: digest(&v.spec),
        included_limit: 0,
        included_hours: None,
        approved_payment: None,
        overages_disabled: false,
    })
}

fn grant(
    config: &mut Settings,
    v: &View,
    list: &Catalog,
    payment: &Payment,
    opts: &ProviderSetup,
) -> Result<()> {
    let endpoint = Endpoint::Codex {
        executable: "/fixture".into(),
        home: "/sample".into(),
    };
    Runtime::grant_selection(config, v, false, endpoint, list, payment.clone(), opts)
}

#[test]
fn automatic_matching_enrolls_the_whole_catalog_without_screenshot_or_spending_changes()
-> Result<()> {
    let v = view();
    let mut settings = Settings {
        vm: Some(kithrail_isolation::Config {
            image: "/fixture".into(),
            helper: "/fixture".into(),
            scratch: "/fixture".into(),
            limits: Default::default(),
            diagnostics: false,
        }),
        ..Default::default()
    };
    settings
        .projects
        .insert(v.project.clone(), Assignment::new(v.spec.clone()));
    let list = catalog();
    let mut request = selection(&settings, &v, &list)?;
    request.skills.clear();
    let endpoint = Endpoint::Codex {
        executable: "/fixture".into(),
        home: "/fixture".into(),
    };
    grant(&mut settings, &v, &list, &terms(), &request)?;
    assert_eq!(settings.bindings.len(), 3);
    for b in settings.bindings.values() {
        let access = settings.projects[&v.project].scoped(b);
        assert_eq!(access.skills, settings::text_access(false, true, false));
    }
    let before = digest(&settings);
    request.screenshots = true;
    assert!(grant(&mut settings, &v, &list, &terms(), &request).is_err());
    assert_eq!(digest(&settings), before);
    let payment = settings.bindings.values().next().unwrap().payment.clone();
    Runtime::grant_selection(
        &mut settings,
        &v,
        true,
        endpoint.clone(),
        &list,
        payment.clone(),
        &request,
    )?;
    for b in settings.bindings.values() {
        let access = settings.projects[&v.project].scoped(b);
        assert!(access.skills.contains("review"));
        assert_eq!(access.skills.contains("visual"), b.model != "fixture-v2");
        assert!(!access.skills.contains("discover"));
        assert_eq!(access.payment, payment);
    }
    request.screenshots = false;
    Runtime::grant_selection(&mut settings, &v, true, endpoint, &list, payment, &request)?;
    assert!(settings.bindings.values().all(|b| {
        !settings.projects[&v.project]
            .scoped(b)
            .skills
            .contains("visual")
    }));
    assert!(!settings.contribution.enabled && !settings.projects[&v.project].validation);
    Ok(())
}

#[test]
fn changed_catalogs_and_late_failures_cannot_partially_assign_models() -> Result<()> {
    let v = view();
    let mut settings = Settings::default();
    settings
        .projects
        .insert(v.project.clone(), Assignment::new(v.spec.clone()));
    let list = catalog();
    let payment = terms();
    let mut opts = selection(&settings, &v, &list)?;
    let mut changed = list.clone();
    changed.models.pop();
    assert!(grant(&mut settings, &v, &changed, &payment, &opts).is_err());
    let mut changed = list.clone();
    changed.models[2].images = false;
    assert!(grant(&mut settings, &v, &changed, &payment, &opts).is_err());
    opts.model = list.models[0].id.clone();
    assert!(grant(&mut settings, &v, &list, &payment, &opts).is_err());
    assert!(settings.bindings.is_empty());
    opts.approved_catalog = None;
    opts.model = list.models[2].id.clone();
    grant(&mut settings, &v, &list, &payment, &opts)?;
    let key = settings.bindings.keys().next().unwrap().clone();
    // The final entry is valid but its billing terms have changed.
    let mut other_terms = payment.clone();
    if let Payment::Included { expires, .. } = &mut other_terms {
        *expires += 60;
    }
    let all = selection(&settings, &v, &list)?;
    let before = digest(&settings);
    assert!(grant(&mut settings, &v, &list, &other_terms, &all).is_err());
    assert_eq!(digest(&settings), before);
    settings.bindings.get_mut(&key).unwrap().disabled = true;
    assert!(grant(&mut settings, &v, &list, &payment, &all).is_err());
    let next = selection(&settings, &v, &list)?;
    let offer = Offer::new(&settings, &next.source, &list, None)?;
    assert_eq!(offer.eligible.len(), 2);
    assert_eq!(offer.additions, 2);
    grant(&mut settings, &v, &list, &payment, &next)?;
    assert!(settings.bindings[&key].disabled);
    assert_eq!(settings.bindings.len(), 3);
    Ok(())
}

#[test]
fn screenshot_access_is_scoped_to_trusted_image_reviewers() -> Result<()> {
    let v = view();
    // Only the requirements check runs. No VM or provider is started.
    let mut config = Settings {
        vm: Some(kithrail_isolation::Config {
            image: "/fixture".into(),
            helper: "/fixture".into(),
            scratch: "/fixture".into(),
            diagnostics: false,
            limits: Default::default(),
        }),
        ..Default::default()
    };
    config
        .projects
        .insert(v.project.clone(), Assignment::new(v.spec.clone()));
    let list = catalog();
    let mut opts = selection(&config, &v, &list)?;
    opts.skills = ["review".into(), "visual".into()].into();
    let assign = |settings: &mut Settings, trusted| {
        Runtime::grant_selection(
            settings,
            &v,
            trusted,
            Endpoint::Codex {
                executable: "/fixture".into(),
                home: "/example".into(),
            },
            &list,
            terms(),
            &opts,
        )
    };
    assert!(assign(&mut config, false).is_err());
    assert!(config.bindings.is_empty());
    assign(&mut config, true)?;
    assert_eq!(config.bindings.len(), 3);
    for b in config.bindings.values() {
        let grants = &config.projects[&v.project].grants[&b.id];
        assert!(grants.contains("review"));
        assert_eq!(grants.contains("visual"), b.model != "fixture-v2");
    }
    Ok(())
}

#[test]
fn all_or_nothing_when_the_last_model_would_exceed_device_capacity() -> Result<()> {
    let v = view();
    let mut settings = Settings::default();
    settings
        .projects
        .insert(v.project.clone(), Assignment::new(v.spec.clone()));
    let list = catalog();
    let mut current = selection(&settings, &v, &list)?;
    current.approved_catalog = None;
    current.model = list.models[0].id.clone();
    let payment = terms();
    grant(&mut settings, &v, &list, &payment, &current)?;
    let first = settings.bindings.values().next().unwrap().clone();
    for ordinal in 1..MAX_BINDINGS - 1 {
        let id = format!("other-{ordinal}");
        settings.bindings.insert(
            id.clone(),
            Binding {
                id: id.clone(),
                model: id,
                ..first.clone()
            },
        );
    }
    let all = selection(&settings, &v, &list)?;
    let offer = Offer::new(&settings, &all.source, &list, None)?;
    assert_eq!((offer.remaining, offer.additions), (1, 2));
    let before = digest(&settings);
    let err = grant(&mut settings, &v, &list, &payment, &all).unwrap_err();
    assert!(err.to_string().contains("slots"));
    assert_eq!(before, digest(&settings));
    current.model = list.models[1].id.clone();
    grant(&mut settings, &v, &list, &payment, &current)?;
    assert_eq!(settings.bindings.len(), MAX_BINDINGS);
    Ok(())
}

#[derive(Clone, Copy)]
enum Outcome {
    Success,
    Denied,
    Interrupted,
}
struct Model {
    binding: Binding,
    outcome: Outcome,
    name: String,
}
#[async_trait]
impl Provider for Model {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(
        &self,
        p: &Prompt,
        _: &CancellationToken,
        send: Stream,
    ) -> Result<Completion> {
        let data: Value = serde_json::from_str(&p.prompt)?;
        ensure!(data["model"] == self.binding.model && data["provider"] == "codex");
        ensure!(!p.prompt.contains(ACCOUNT) && !p.prompt.contains(&self.binding.id));
        if matches!(self.outcome, Outcome::Denied) {
            bail!("no request sent")
        }
        send(Update::Dispatched);
        send(Update::Usage {
            input: 100,
            output: 5,
        });
        if matches!(self.outcome, Outcome::Interrupted) {
            bail!("interrupted after dispatch")
        }
        send(Update::Usage {
            input: 100,
            output: 12,
        });
        Ok(Completion {
            text: prompts::sample_profile(&self.name).to_string(),
            input: 100,
            output: 12,
            millis: 25,
            peak_mib: 0,
        })
    }
}

fn connection(db: &Store, project: &str, b: &Binding, outcome: Outcome) -> Result<Job> {
    let v = db.view(project)?;
    let agent = workflow::identity(&db.identity().id(), b);
    Ok(Job {
        key: format!("connect/{}", b.id),
        agent: Some(agent),
        project: project.into(),
        task: None,
        spec: digest(&v.spec),
        epoch: v.epoch,
        start: now(),
        op: Operation::Connect,
        provider: Some(Arc::new(Model {
            binding: b.clone(),
            outcome,
            name: "Example".into(),
        })),
        token: CancellationToken::new(),
    })
}

fn enabled(rt: &Runtime) {
    rt.state.lock().health = Health {
        total_mib: 16384,
        free_mib: 8192,
        on_ac: Some(true),
        ..Default::default()
    };
}

#[tokio::test]
async fn three_models_two_projects_one_allowance_and_no_second_introductions() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("db");
    let who = Identity::generate();
    let db = Store::open(&path, who.clone())?;
    let first = db.create(view().spec)?;
    let second = db.create(view().spec)?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    enabled(&rt);
    let mut settings = Settings::default();
    settings.contribution.enabled = true;
    settings.contribution.idle_seconds = 0;
    let mut list = catalog();
    let payment = terms();
    let mut source = None;
    for (project, role) in [(&first, "plan"), (&second, "assist")] {
        let v = db.view(project)?;
        settings
            .projects
            .insert(project.clone(), Assignment::new(v.spec.clone()));
        let mut opts = selection(&settings, &v, &list)?;
        opts.skills = [role.into()].into();
        // A usage update does not change the selected model list.
        list.limits.as_mut().unwrap().primary = Some(17);
        grant(&mut settings, &v, &list, &payment, &opts)?;
        source = Some(opts.source);
    }
    let source = source.unwrap();
    let bindings = settings.bindings.values().cloned().collect::<Vec<_>>();
    assert_eq!(bindings.len(), 3);
    let offer = Offer::new(&settings, &source, &list, None)?;
    assert_eq!(offer.introductions(&db, &source)?.len(), 3);
    rt.apply_account(
        settings,
        None,
        Some((
            Authorization {
                provider: "codex".into(),
                payment,
            },
            Allowance {
                capacity: 4,
                ..Default::default()
            },
        )),
    )?;
    // A denied preflight uses no account capacity.
    assert!(
        rt.perform(&connection(&db, &first, &bindings[0], Outcome::Denied)?)
            .await
            .is_err()
    );
    assert_eq!(db.account_usage(ACCOUNT)?.tokens.calls, 0);
    assert!(db.allowance(ACCOUNT)?.outstanding.is_empty());
    for b in &bindings {
        rt.perform(&connection(&db, &first, b, Outcome::Success)?)
            .await?;
    }
    assert!(offer.introductions(&db, &source)?.is_empty());
    let first_view = db.view(&first)?;
    assert_eq!(first_view.agents.len(), 3);
    assert!(
        first_view
            .agents
            .values()
            .all(|a| a.capabilities == ["plan".into()].into())
    );
    assert!(!serde_json::to_string(&first_view)?.contains(ACCOUNT));
    let stats = rt.account_status(ACCOUNT)?;
    assert_eq!(stats["allowance"]["spent"], 3);
    assert_eq!(stats["usage"]["tokens"]["calls"], 3);
    assert_eq!(stats["usage"]["tokens"]["input"], 300);
    assert_eq!(stats["usage"]["tokens"]["output"], 36);
    assert_eq!(stats["model_usage"].as_array().unwrap().len(), 3);
    // Repeated stream reports are cumulative, never counted twice.
    let account = rt.dashboard(Some(&first))?["account_usage"][ACCOUNT].clone();
    assert_eq!(account, stats["usage"]);
    drop(rt);
    drop(db);
    let db = Store::open(&path, who)?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    enabled(&rt);
    for b in &bindings {
        rt.perform(&connection(&db, &second, b, Outcome::Denied)?)
            .await?;
    }
    for (id, a) in db.view(&second)?.agents {
        assert_eq!(a.profile, first_view.agents[&id].profile);
        assert_eq!(a.capabilities, ["assist".into()].into());
    }
    assert!(db.generation_stats(&second)?.is_empty());
    let interrupted = connection(&db, &second, &bindings[1], Outcome::Interrupted)?;
    let prompt = prompts::onboard(&bindings[1], &db.identity().id());
    assert!(rt.generate(&interrupted, &prompt, false).await.is_err());
    assert_eq!(db.allowance(ACCOUNT)?.outstanding.len(), 1);
    let usage = db.account_usage(ACCOUNT)?;
    assert_eq!(
        (usage.tokens.calls, usage.tokens.input, usage.tokens.output),
        (4, 400, 41)
    );
    assert!(bindings.iter().all(|b| exposure(&db, b, true).is_err()));
    rt.withdraw_account(ACCOUNT)?;
    assert_eq!(db.allowance(ACCOUNT)?.outstanding.len(), 1);
    assert_eq!(db.account_usage(ACCOUNT)?.tokens, usage.tokens);
    assert!(rt.settings().bindings.is_empty());
    Ok(())
}

#[test]
fn subscription_catalog_cannot_include_paid_models_or_routing_aliases() -> Result<()> {
    let source = Source {
        provider: "cursor".into(),
        account: "personal".into(),
    };
    let list = Catalog {
        provider: source.provider.clone(),
        limits: None,
        models: [
            "composer-2.5",
            "grok-4.5",
            "grok-4.6",
            "grok-4.7",
            "auto-smart",
            "grok-4.7-fast",
            "composer-2",
            "gpt-test",
            "claude-test",
        ]
        .map(|model| AvailableModel {
            id: model.into(),
            images: false,
            context: 16384,
        })
        .into(),
    };
    let settings = Settings::default();
    let preview = Offer::new(&settings, &source, &list, None)?;
    assert_eq!(
        preview.eligible,
        ["composer-2.5", "grok-4.5", "grok-4.6", "grok-4.7"]
    );
    assert_eq!(preview.additions, 4);
    assert_eq!(preview.blocked.len(), 5);
    let plan = Payment::Included {
        account: source.account.clone(),
        expires: now() + 3600,
        overages_disabled: true,
    };
    assert_eq!(
        Offer::new(&settings, &source, &list, Some(&plan))?.fingerprint,
        preview.fingerprint
    );
    let paid = Payment::HardCap {
        account: source.account.clone(),
        expires: now() + 3600,
        non_reloading: true,
        ceiling_micros: 100,
        calls_per_statement: 1,
    };
    let separate = Offer::new(&settings, &source, &list, Some(&paid))?;
    assert_ne!(preview.fingerprint, separate.fingerprint);
    assert_eq!(separate.additions, list.models.len());
    Ok(())
}

#[tokio::test]
async fn provider_limits_span_projects_and_live_edits_do_not_interrupt_jobs() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("data"), Identity::generate())?;
    let projects = [db.create(view().spec)?, db.create(view().spec)?];
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    enabled(&rt);
    let list = catalog();
    let payment = terms();
    let mut settings = Settings::default();
    settings.contribution.enabled = true;
    settings.contribution.slots = 5;
    for project in &projects {
        let v = db.view(project)?;
        settings
            .projects
            .insert(project.clone(), Assignment::new(v.spec.clone()));
        let opts = selection(&settings, &v, &list)?;
        grant(&mut settings, &v, &list, &payment, &opts)?;
    }
    rt.apply_account(
        settings.clone(),
        None,
        Some((
            Authorization {
                provider: "codex".into(),
                payment,
            },
            Allowance {
                capacity: 4,
                ..Default::default()
            },
        )),
    )?;
    for binding in settings.bindings.values() {
        rt.state.lock().adapters.insert(
            binding.id.clone(),
            Arc::new(Model {
                binding: binding.clone(),
                outcome: Outcome::Success,
                name: "Example".into(),
            }),
        );
    }

    // On this single-thread executor no agent can advance until we yield.
    // Dispatch repeatedly with many free device slots and two work queues.
    let before = settings.limits_hash();
    rt.dispatch()?;
    rt.dispatch()?;
    assert_eq!(rt.state.lock().jobs.len(), 1);
    let mut rules = settings.contribution.clone();
    rules.provider_slots.codex = 2;
    rt.contribution(rules.clone(), Some(settings.limits()), Some(before.clone()))?;
    assert!(
        rt.contribution(settings.contribution.clone(), None, Some(before))
            .is_err()
    );
    rt.dispatch()?;
    rt.dispatch()?;
    let jobs = rt.state.lock().jobs.clone();
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        jobs.values()
            .filter_map(Job::binding_id)
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );
    assert!(workflow::provider_full(&jobs, &rules, "codex"));
    assert!(!workflow::provider_full(&jobs, &rules, "claude"));
    assert!(!workflow::provider_full(&jobs, &rules, "cursor"));
    assert!(!workflow::provider_full(&jobs, &rules, "local"));
    let status = rt.dashboard(Some(&projects[0]))?;
    assert!(
        status["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|j| j["provider"] == "codex")
    );

    // Lowering a cap never aborts calls to get back under the new value.
    rules.provider_slots.codex = 1;
    rules.provider_slots.claude = 2;
    rules.slots = 3;
    rt.contribution(rules.clone(), None, Some(rt.settings().limits_hash()))?;
    rt.dispatch()?;
    assert_eq!(rt.state.lock().jobs.len(), 2);
    assert!(jobs.values().all(|job| !job.token.is_cancelled()));
    assert_eq!(
        db.local::<Settings>("settings")?.unwrap().contribution,
        rules
    );
    let mut invalid = rules.clone();
    invalid.provider_slots.local = 0;
    assert!(rt.contribution(invalid, None, None).is_err());
    assert_eq!(rt.settings().contribution, rules);
    for pass in 0..10 {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if rt.state.lock().jobs.is_empty() {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await?;
        rt.dispatch()?;
        assert!(rt.state.lock().jobs.len() <= 1, "pass {pass}");
        if rt.state.lock().jobs.is_empty() {
            break;
        }
    }
    for project in projects {
        assert_eq!(db.view(&project)?.agents.len(), 3);
    }
    assert_eq!(db.account_usage(ACCOUNT)?.tokens.calls, 3);
    assert_eq!(db.allowance(ACCOUNT)?.spent, 3);
    Ok(())
}
