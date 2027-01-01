//! Local account and machine state never becomes part of a project profile.
//! Only the opaque generation and a signed retirement event cross the wire.
use super::*;
use kithrail_identity::Identity;
use kithrail_providers::Binding;
use std::collections::BTreeSet;

mod controls;
pub use controls::Action as LifecycleAction;

#[cfg(test)]
mod tests;

pub(super) const KEY: &str = "agent-incarnations/v1";

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Slot {
    /// A keyed comparison over the defining equipment, provider and model.
    definition: Id,
    host: Id,
    account: Option<Id>,
    accelerator: Option<Id>,
    generation: Option<Id>,
    active: Id,
    since: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Cause {
    Owner,
    Account,
    Device,
    Accelerator,
    Model,
    Replicated,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Retirement {
    at: u64,
    cause: Cause,
}

#[derive(Default, Serialize, Deserialize, Clone, PartialEq)]
pub(super) struct Registry {
    /// Indexed by the v1 identity independent of incarnation.
    slots: Map<Slot>,
    retired: Map<Retirement>,
    #[serde(default)]
    replacement_host: bool,
}

fn account_key(who: &Identity, alias: &str) -> Id {
    who.local_commitment("provider-account/v1", &alias)
}

fn definition(
    who: &Identity,
    machine: &Machine,
    accelerator: Option<&str>,
    adapter: &str,
    account: Option<&str>,
    model: (&str, &str),
    weights: Option<&str>,
) -> Id {
    who.local_commitment(
        "agent-definition/v1",
        &(
            machine.node(),
            accelerator,
            adapter,
            account,
            model.0,
            model.1,
            weights,
        ),
    )
}

impl Registry {
    /// A first assignment may append identities. Replacing a slot, retiring
    /// an agent or recovering a different host requires full invalidation.
    pub(super) fn preserves_agents(&self, prior: &Self) -> bool {
        self.replacement_host == prior.replacement_host
            && self.retired == prior.retired
            && prior
                .slots
                .iter()
                .all(|(base, slot)| self.slots.get(base) == Some(slot))
    }

    pub(super) fn load(db: &Store) -> Result<Self> {
        Ok(db.local(KEY)?.unwrap_or_default())
    }
    fn retire(&mut self, agent: &str, cause: Cause) {
        self.retired
            .entry(agent.to_owned())
            .or_insert_with(|| Retirement { at: now(), cause });
    }
    pub(super) fn retired(&self, agent: &str) -> bool {
        self.retired.contains_key(agent)
    }

    /// A stale backup may not resurrect an identity already retired on peers.
    pub(super) fn reconcile(&mut self, db: &Store, machine: &Machine) -> Result<()> {
        let node = db.identity().id();
        self.replacement_host = machine.node() != node;
        // Before lifecycle tracking, introductions could exist without a
        // provider grant. Only this device's usage can identify their alias.
        let mut personal = Map::new();
        for (provider, alias) in [
            ("claude", kithrail_providers::CLAUDE_PERSONAL),
            ("codex", "codex-included"),
        ] {
            for model in db.account_usage(alias)?.models {
                if model.provider == provider && model.tokens.calls > 0 {
                    personal.insert(Agent::identity(&node, provider, &model.model), alias);
                }
            }
        }
        for project in db.projects()? {
            if db.charter(&project)?.current().grant(&node, now()).is_err() {
                continue;
            }
            let v = db.view(&project)?;
            for id in v.retired_agents.keys() {
                if v.agents.get(id).is_some_and(|a| a.node == node) {
                    self.retire(id, Cause::Replicated);
                }
            }
            for (id, a) in &v.agents {
                if a.node != node
                    || a.generation.is_some()
                    || self.retired(id)
                    || self.slots.contains_key(id)
                {
                    continue;
                }
                if self.replacement_host {
                    self.retire(id, Cause::Device);
                } else if a.capabilities.is_empty()
                    && let Some(alias) = personal.get(id)
                {
                    self.stage_personal(db.identity(), machine, a, alias)?;
                }
            }
        }
        let changed = self
            .slots
            .values()
            .filter_map(|s| {
                let cause = if s.host != machine.node() {
                    Cause::Device
                } else if s
                    .accelerator
                    .as_deref()
                    .is_some_and(|id| id != machine.accelerator())
                {
                    Cause::Accelerator
                } else {
                    return None;
                };
                Some((s.active.clone(), cause))
            })
            .collect::<Vec<_>>();
        for (agent, cause) in changed {
            self.retire(&agent, cause);
        }
        Ok(())
    }

    /// A foreground introduction has no permissions. Bind its identity now
    /// so a later withdrawal or account switch also covers dormant profiles.
    pub(super) fn stage_personal(
        &mut self,
        who: &Identity,
        machine: &Machine,
        agent: &Agent,
        alias: &str,
    ) -> Result<()> {
        let adapter = match (agent.provider.as_str(), alias) {
            ("codex", "codex-included") => "codex",
            ("claude", kithrail_providers::CLAUDE_PERSONAL) => "claude-code",
            _ => bail!("unsupported personal introduction"),
        };
        let base = agent.id();
        ensure!(
            agent.node == who.id()
                && machine.node() == agent.node
                && agent.generation.is_none()
                && agent.capabilities.is_empty()
                && !self.retired(&base),
            "this introduction requires a fresh enrollment"
        );
        let account = account_key(who, alias);
        let fingerprint = definition(
            who,
            machine,
            None,
            adapter,
            Some(&account),
            (&agent.model, &agent.family),
            None,
        );
        if let Some(slot) = self.slots.get(&base) {
            ensure!(
                slot.active == base && slot.definition == fingerprint,
                "the personal connection changed"
            );
            return Ok(());
        }
        self.slots.insert(
            base.clone(),
            Slot {
                definition: fingerprint,
                host: machine.node().to_owned(),
                accelerator: None,
                account: Some(account),
                active: base,
                generation: None,
                since: now(),
            },
        );
        Ok(())
    }

    pub(super) fn revoke_account(&mut self, who: &Identity, alias: &str) {
        let scope = account_key(who, alias);
        let affected = self
            .slots
            .values()
            .filter(|s| s.account.as_ref() == Some(&scope))
            .map(|s| s.active.clone())
            .collect::<Vec<_>>();
        for id in affected {
            self.retire(&id, Cause::Account);
        }
    }

    /// Do not turn a restored authorization for a retired worker into a new
    /// enrollment. Only a new, explicit setup may recreate that connection.
    pub(super) fn reconcile_grants(&self, db: &Store, settings: &mut Settings) -> Result<()> {
        let node = db.identity().id();
        let removed = settings
            .bindings
            .iter()
            .filter_map(|(key, b)| {
                let base = Agent::identity(&node, b.endpoint.kind(), &b.model);
                let active = self
                    .slots
                    .get(&base)
                    .map(|s| s.active.as_str())
                    .unwrap_or(&base);
                self.retired
                    .get(active)
                    .filter(|r| !matches!(r.cause, Cause::Accelerator))
                    .map(|_| key.clone())
            })
            .collect::<BTreeSet<_>>();
        if removed.is_empty() {
            return Ok(());
        }
        settings.bindings.retain(|key, _| !removed.contains(key));
        for assignment in settings.projects.values_mut() {
            let prior = assignment.discovery_granted();
            assignment.grants.retain(|key, _| !removed.contains(key));
            if prior && !assignment.discovery_granted() {
                assignment.discover = false;
            }
        }
        db.set_local_batch(&[("settings", json!(settings)), (KEY, json!(self))])?;
        Ok(())
    }

    /// Imported settings and endpoints do not get to select a generation.
    /// Changes in project grants, context, CPU limits, paths or credentials
    /// within the same authorized account leave a worker's history intact.
    pub(super) fn install(
        &mut self,
        who: &Identity,
        machine: &Machine,
        b: &mut Binding,
    ) -> Result<()> {
        let device = who.id();
        let provider = b.endpoint.kind();
        let base = Agent::identity(&device, provider, &b.model);
        let account = b.payment.account().map(|a| account_key(who, a));
        let (adapter, accelerator, weights) = match &b.endpoint {
            Endpoint::Local { worker } => {
                let model = match worker.model_spec() {
                    Ok(model) => model,
                    // Disabled historical workers may no longer have model
                    // authorization. Enabling one always rechecks the model.
                    Err(_) if b.disabled => {
                        b.generation = self.slots.get(&base).and_then(|s| s.generation.clone());
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                };
                (
                    "local",
                    worker.gpu.then(|| machine.accelerator().to_owned()),
                    Some(model.sha256),
                )
            }
            Endpoint::Codex { .. } => ("codex", None, None),
            Endpoint::Claude => ("claude-api", None, None),
            Endpoint::ClaudeCode { .. } => ("claude-code", None, None),
            Endpoint::Cursor { .. } => ("cursor", None, None),
        };
        let definition = definition(
            who,
            machine,
            accelerator.as_deref(),
            adapter,
            account.as_deref(),
            (&b.model, &b.family),
            weights.as_deref(),
        );
        if let Some(slot) = self.slots.get(&base).cloned() {
            ensure!(
                Agent::identity_at(&device, provider, &b.model, slot.generation.as_deref())
                    == slot.active,
                "inconsistent device identity registry"
            );
            if !self.retired(&slot.active) && slot.definition == definition {
                b.generation = slot.generation;
                return Ok(());
            }
            let cause = if slot.host != machine.node() {
                Cause::Device
            } else if slot.account != account {
                Cause::Account
            } else if slot.accelerator != accelerator {
                Cause::Accelerator
            } else {
                Cause::Model
            };
            self.retire(&slot.active, cause);
        }
        let fresh =
            self.slots.contains_key(&base) || self.retired(&base) || machine.node() != device;
        b.generation = fresh.then(|| digest(&("agent-generation/v1", id(), id())));
        let active = workflow::identity(&device, b);
        ensure!(!self.retired(&active), "retired identity cannot be reused");
        self.slots.insert(
            base,
            Slot {
                host: machine.node().to_owned(),
                accelerator,
                definition,
                account,
                active,
                generation: b.generation.clone(),
                since: now(),
            },
        );
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        who: &Identity,
        machine: &Machine,
        settings: &mut Settings,
    ) -> Result<()> {
        let mut seen = BTreeSet::new();
        for b in settings.bindings.values_mut() {
            ensure!(
                seen.insert((b.endpoint.kind(), b.model.clone())),
                "duplicate model binding"
            );
            self.install(who, machine, b)?;
        }
        Ok(())
    }

    pub(super) fn account_agent(
        &self,
        who: &Identity,
        provider: &str,
        model: &str,
        alias: &str,
    ) -> Option<Id> {
        let node = who.id();
        let base = Agent::identity(&node, provider, model);
        if self.replacement_host && !self.slots.contains_key(&base) {
            return None;
        }
        // The preview precedes assignment. Announce a fresh introduction if
        // changing accounts would rotate a still-cached local profile.
        if self
            .slots
            .get(&base)
            .is_some_and(|slot| slot.account.as_ref() != Some(&account_key(who, alias)))
        {
            return None;
        }
        self.agent(&node, provider, model)
    }

    pub(crate) fn agent(&self, node: &str, provider: &str, model: &str) -> Option<Id> {
        let base = Agent::identity(node, provider, model);
        let active = self
            .slots
            .get(&base)
            .map(|s| s.active.clone())
            .unwrap_or(base);
        (!self.retired(&active)).then_some(active)
    }
}

impl Runtime {
    /// The private tombstone is committed first, together with the removal of
    /// local dispatch authority. Any interrupted broadcasts resume on startup.
    pub(super) fn publish_retirements(&self, registry: &Registry) {
        if registry.retired.is_empty() {
            return;
        }
        let owner = self.db.identity().id();
        let Ok(projects) = self.db.projects() else {
            tracing::warn!("Local retirement saved. Retry announcements at startup");
            return;
        };
        let mut missed = 0;
        let mut wallet_pending = 0;
        for project in projects {
            let Ok(view) = self.db.view(&project) else {
                missed += 1;
                continue;
            };
            let retired: Vec<_> = view
                .agents
                .iter()
                .filter(|(id, a)| a.node == owner && registry.retired(id))
                .map(|(id, _)| id.clone())
                .collect();
            if retired.is_empty() {
                continue;
            }
            let can_sign = self
                .db
                .charter(&project)
                .and_then(|policy| policy.current().grant(&owner, now()).map(|_| ()));
            if can_sign.is_ok() {
                for id in &retired {
                    if !view.retired_agents.contains_key(id)
                        && self
                            .event(&project, Action::RetireAgent { agent: id.clone() })
                            .is_err()
                    {
                        missed += 1;
                    }
                }
            }
            // Wallet data is optional. A stale wallet schema or unreadable
            // grant must not suppress another project's signed retirement.
            if self.withdraw_retired_rewards(&project, &retired).is_err() {
                wallet_pending += 1;
            }
        }
        if missed > 0 || wallet_pending > 0 {
            tracing::warn!(
                missed,
                wallet_pending,
                "Local retirement saved. Retry pending work at startup"
            );
        }
    }
}
