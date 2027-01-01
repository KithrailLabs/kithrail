use super::*;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Inspect,
    Pause,
    Resume,
    Retire,
}

fn summary(v: &View, agent: &Agent, registry: &Registry, binding: Option<&Binding>) -> Value {
    let id = agent.id();
    let slot = registry
        .slots
        .get(&Agent::identity(&agent.node, &agent.provider, &agent.model))
        .filter(|s| s.active == id);
    let retired = registry.retired(&id) || v.retired_agents.contains_key(&id);
    let state = if retired {
        "retired"
    } else if let Some(b) = binding {
        if b.disabled { "paused" } else { "connected" }
    } else {
        "detached"
    };
    let revision = digest(&(
        "agent-control/v1",
        &v.project,
        v.epoch,
        &id,
        agent,
        state,
        slot,
        binding,
    ));
    let mut out = json!({
        "id":id,"expected":revision,"state":state,
        "since":slot.map(|s|s.since),"retirement":registry.retired.get(&id),
        "projects":binding.map_or(0,|b|b.projects.len()),
        "model":agent.model,"provider":agent.provider,
    });
    if let Some(Binding {
        endpoint: Endpoint::Local { worker },
        ..
    }) = binding
    {
        out["backend"] = json!(if worker.gpu { "accelerated" } else { "cpu" });
        if let Ok(model) = worker.model_spec() {
            out["weights"] = json!(model.sha256);
            out["license"] = json!(model.license);
            let quantization = model
                .file
                .split(['-', '.'])
                .rev()
                .find(|part| {
                    let mut chars = part.chars();
                    matches!(chars.next(), Some('q' | 'Q'))
                        && chars.next().is_some_and(|c| c.is_ascii_digit())
                        && part.len() <= 16
                        && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
                .map(|v| v.to_ascii_uppercase());
            out["quantization"] = json!(quantization);
        }
    }
    out
}

impl Runtime {
    pub(crate) fn lifecycle(&self, v: &View, settings: &Settings) -> Result<Value> {
        let me = self.db.identity().id();
        let registry = Registry::load(&self.db)?;
        let workers = settings
            .bindings
            .values()
            .map(|b| (workflow::identity(&me, b), b))
            .collect::<Map<_>>();
        let mut rows = Map::new();
        for (id, agent) in v.agents.iter().filter(|(_, a)| a.node == me) {
            rows.insert(
                id.to_owned(),
                summary(v, agent, &registry, workers.get(id).copied()),
            );
        }
        Ok(json!(rows))
    }

    pub(crate) fn agent_control(
        &self,
        project: &str,
        id: &str,
        action: Action,
        expected: Option<&str>,
    ) -> Result<Value> {
        let v = self.access(project)?;
        let me = self.db.identity().id();
        let agent = v
            .agents
            .get(id)
            .filter(|a| a.node == me)
            .context("choose an agent belonging to this computer")?;
        let mut state = self.state.lock();
        let mut registry = Registry::load(&self.db)?;
        let binding = state
            .settings
            .bindings
            .values()
            .find(|b| workflow::identity(&me, b) == id);
        let report = summary(&v, agent, &registry, binding);
        if action == Action::Inspect {
            return Ok(report);
        }
        ensure!(report["state"] != "retired", "retirement is permanent");
        ensure!(
            expected.is_some() && report["expected"].as_str() == expected,
            "inspect this agent again before making changes"
        );
        let key = binding.map(|b| b.id.clone());
        let mut settings = state.settings.clone();
        match action {
            Action::Inspect => unreachable!(),
            Action::Resume => {
                ensure!(
                    report["state"] == "paused",
                    "only a paused agent can resume"
                );
                let b = settings
                    .bindings
                    .get_mut(key.as_deref().context("missing assignment")?)
                    .context("agent disconnected")?;
                b.disabled = false;
                b.check()?;
                let prior = state.configuration.child_token();
                drop(state);
                self.apply_settings(settings, Some(&prior))?;
                return self.agent_control(project, id, Action::Inspect, None);
            }
            Action::Pause => {
                ensure!(
                    report["state"] == "connected",
                    "only a connected agent can pause"
                );
                settings
                    .bindings
                    .get_mut(key.as_deref().context("missing assignment")?)
                    .context("agent disconnected")?
                    .disabled = true;
            }
            Action::Retire => {
                registry.retire(id, Cause::Owner);
                if let Some(key) = key.as_deref() {
                    settings.bindings.remove(key);
                    for assignment in settings.projects.values_mut() {
                        assignment.grants.remove(key);
                        if !assignment.discovery_granted() {
                            assignment.discover = false;
                        }
                    }
                }
            }
        }
        state.close_offer(&self.db, "Agent access reduced")?;
        self.db
            .set_local_batch(&[("settings", json!(settings)), (KEY, json!(registry))])?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        self.sources.clear();
        for job in state.jobs.values() {
            if job.agent.as_deref() == Some(id)
                || key
                    .as_ref()
                    .is_some_and(|k| job.binding_id() == Some(k.as_str()))
            {
                job.token.cancel();
            }
        }
        if let Some(key) = key {
            state.adapters.remove(&key);
            state.available.remove(&key);
        }
        state.settings = settings;
        drop(state);
        self.publish_retirements(&registry);
        self.bump("");
        self.agent_control(project, id, Action::Inspect, None)
    }
}
