//! An optional, node-local handoff to an independent wallet. Disabled nodes
//! never query settlement. A project receipt and a grant to earn are separate.
use super::*;
use kithrail_identity::Signed;
use pairing::Challenge;
pub(crate) use pairing::network as check_private_chain;

mod dispatch;
mod pairing;
mod pool_statement;
mod proof;
mod statement;
pub use statement::SignedStatement;
#[cfg(test)]
pub(crate) mod tests;
pub use dispatch::FarmBinding;
pub use pairing::{ContractProfile, Response as PairingResponse};
pub use proof::WorkHandoff;

const SESSION: &str = "private-rewards/session/v1";
const REGISTRATION: &str = "kithrail/private-agent-registration/v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum RewardRequest {
    Status,
    Enable,
    Disable,
    Revoke,
    Challenge {
        chain_id: u64,
        address: String,
    },
    ContractChallenge {
        profile: Box<ContractProfile>,
        expected: Id,
    },
    ImportStatement {
        statement: Box<SignedStatement>,
        source: Option<String>,
    },
    ImportPoolStatement {
        statement: Box<pool_statement::SignedPoolStatement>,
    },
    ForgetPoolStatement,
    ForgetStatement,
    Pair {
        response: Box<PairingResponse>,
    },
    Registration {
        project: Id,
        agent: Id,
    },
    Receipt {
        project: Id,
        candidate: Id,
        agent: Id,
        kind: Option<ContributionKind>,
        contribution: Option<Id>,
    },
    Parts {
        project: Id,
        candidate: Id,
    },
    Handoff {
        project: Id,
        candidate: Id,
        agent: Id,
        kind: Option<ContributionKind>,
        contribution: Option<Id>,
        acknowledge_private: bool,
    },
    Withdraw {
        project: Id,
        agent: Id,
    },
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    enabled: bool,
    pending: Option<Signed<Challenge>>,
    active: Option<Activation>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Activation {
    pairing: PairingResponse,
    at: u64,
    grants: Map<Registration>,
    // Dispatch authority is local. Withdrawing and reissuing in the same
    // second must invalidate even an unused, correctly signed permit.
    #[serde(default)]
    dispatch: Map<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    statement: Option<SignedStatement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pool_statement: Option<pool_statement::SignedPoolStatement>,
    // These local flags belong to the current signed observations only.
    // Changing the clock cannot make an expired observation current again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    account_historical: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pool_historical: bool,
}

// Stable wire order. Scope identifiers match the corresponding signed
// Kithrail contribution. No model labels, host properties or aliases leave.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    version: u16,
    chain_id: u64,
    device: Id,
    address: String,
    node: Id,
    agent: Id,
    activation: Id,
    activated_at: u64,
    project: Id,
    participant: Id,
    worker: String,
}

fn grant(project: &str, agent: &str) -> String {
    digest(&("rewards/grant/v1", project, agent))
}

// Keep registration keys and dispatch nonces out of the dashboard. The map
// retains the key order used by the existing private scheduler commitment.
#[derive(Default)]
struct ProjectGrants {
    device: bool,
    agents: Map<Id>,
    scheduler: bool,
}

#[derive(PartialEq, Eq)]
pub(crate) struct ActivityPairing {
    pub(crate) chain_id: u64,
    pub(crate) network: Option<String>,
    session: Id,
}

impl Runtime {
    /// An enabled preference or an unsigned challenge is not a pairing.
    /// The dashboard rechecks this value after every relay round trip.
    pub(crate) fn activity_pairing(&self) -> Result<ActivityPairing> {
        let _serial = self.reward_gate.lock();
        let active = self
            .reward_session()?
            .filter(|s| s.enabled)
            .and_then(|s| s.active)
            .context("Pair a wallet to see KITH activity.")?;
        let c = &active.pairing.challenge;
        check_private_chain(c.value.chain_id)?;
        ensure!(
            c.value.device == self.db.identity().id() && now() >= active.at,
            "Review wallet pairing on this device."
        );
        let statement = statement::view(&active, &c.value.device, now())?;
        let network = c
            .value
            .contract
            .as_ref()
            .map(|p| p.network.clone())
            .or_else(|| statement["network"].as_str().map(str::to_owned));
        Ok(ActivityPairing {
            chain_id: c.value.chain_id,
            network,
            session: c.hash(),
        })
    }
    fn reward_session(&self) -> Result<Option<Session>> {
        self.db.local(SESSION)
    }

    // Reporting requires a separate approval. Reuse only the owner's
    // preferred account as a constraint, never their grant to earn.
    pub(super) fn workforce_account(&self) -> Result<Option<(u64, String)>> {
        let session = self
            .reward_session()?
            .filter(|s| s.enabled)
            .context("Enable the private KITH option before approving a workforce.")?;
        let Some(a) = session.active else {
            return Ok(None);
        };
        let c = a.pairing.challenge.value;
        ensure!(
            c.contract.is_none(),
            "This workforce signer requires a disposable test account."
        );
        ensure!(
            c.device == self.db.identity().id() && a.at <= now(),
            "Check this computer's wallet and clock."
        );
        Ok(Some((c.chain_id, c.address)))
    }

    /// Project only from this wallet activation and the selected, authorized
    /// Core view. A registration file is local consent, not evidence of an NFT.
    fn project_grants(&self, view: &View, active: &Activation) -> Result<Option<ProjectGrants>> {
        let at = now();
        let device = self.db.identity().id();
        let policy = self.db.charter(&view.project)?;
        let Ok(member) = policy.current().execution_grant(&device, at) else {
            return Ok(None);
        };
        let challenge = &active.pairing.challenge;
        let c = &challenge.value;
        if view.epoch != policy.current().epoch || c.device != device || at < active.at {
            return Ok(None);
        }
        let activation = challenge.hash();
        let scope = view.contribution_scope();
        let matches = |key: &str, kind: &str, account: &str| {
            active.grants.get(key).is_some_and(|r| {
                r.version == 1
                    && r.project == scope
                    && r.device == device
                    && r.worker == kind
                    && r.activation == activation
                    && r.chain_id == c.chain_id
                    && r.address == c.address
                    && (active.at..=at).contains(&r.activated_at)
                    && r.participant == digest(&("contribution/participant/v1", &scope, account))
            })
        };
        let mut grants = ProjectGrants {
            device: matches(&grant(&view.project, "device"), "device", &device),
            ..Default::default()
        };
        let registry = incarnation::Registry::load(&self.db)?;
        for (id, worker) in &view.agents {
            if worker.node != device
                || worker.capabilities.is_empty()
                || view.retired_agents.contains_key(id)
                || registry.retired(id)
            {
                continue;
            }
            let key = grant(&view.project, id);
            if matches(&key, "agent", id) {
                // Pinning can precede sign-in, loading a model and enabling
                // contribution. Dispatch checks the actual binding and limits.
                grants.scheduler |= worker.provider == "local"
                    && (worker.capabilities.contains("implement")
                        || (member.trusted && worker.capabilities.contains("review")));
                grants.agents.insert(key, id.clone());
            }
        }
        Ok(Some(grants))
    }
    /// A benchmark belongs to a device. Never register an agent as a
    /// side effect of starting a test. Keep the dispatch nonce local.
    pub(super) fn benchmark_registration(&self, project: &str, scope: &str) -> Result<(Id, Id)> {
        let active = self
            .reward_session()?
            .filter(|s| s.enabled)
            .and_then(|s| s.active)
            .context("pair a private test wallet first")?;
        let key = grant(project, "device");
        let registration = active
            .grants
            .get(&key)
            .context("register this device first")?;
        let nonce = active
            .dispatch
            .get(&key)
            .context("register this device again")?;
        let device = self.db.identity();
        ensure!(
            registration.project == scope
                && registration.worker == "device"
                && registration.device == device.id()
                && registration.activation == active.pairing.challenge.hash()
                && registration.activated_at >= active.at
                && registration.activated_at <= now(),
            "benchmark device enrollment changed"
        );
        let signed = device.sign(REGISTRATION, registration.clone());
        Ok((digest(&signed), digest(&("study-activation/v1", nonce))))
    }
    /// Bind paid scheduler authority to one activation and the current
    /// project registrations. A withdrawal must take effect even when the
    /// owner pairs the same account or registers the same worker again.
    pub(super) fn farm_recipient(&self, view: &View) -> Result<(Id, u64, String)> {
        let active = self
            .reward_session()?
            .filter(|s| s.enabled)
            .and_then(|s| s.active)
            .context("pair a private test wallet before pinning a paid scheduler")?;
        let challenge = &active.pairing.challenge;
        let activation = challenge.hash();
        let grants = self
            .project_grants(view, &active)?
            .context("check this project's execution permissions")?;
        ensure!(
            grants.scheduler,
            "register a local implementation or trusted review agent for this project before pinning a paid scheduler"
        );
        let agents = grants
            .agents
            .keys()
            .map(|key| (&active.grants[key], active.dispatch.get(key)))
            .collect::<Vec<_>>();
        Ok((
            digest(&("farm-recipient/v1", activation, agents)),
            challenge.value.chain_id,
            challenge.value.address.clone(),
        ))
    }

    pub(super) fn farm_activation(&self, project: &str, agent: &str, scope: &str) -> Result<Id> {
        let active = self
            .reward_session()?
            .filter(|s| s.enabled)
            .and_then(|s| s.active)
            .context("pair a private test wallet before accepting a farm assignment")?;
        let reg = active
            .grants
            .get(&grant(project, agent))
            .context("register this worker for the project first")?;
        ensure!(
            reg.project == scope
                && reg.worker == "agent"
                && reg.device == self.db.identity().id()
                && reg.activation == active.pairing.challenge.hash()
                && reg.activated_at <= now(),
            "reward activation changed"
        );
        Ok(digest(&(
            "local-dispatch-grant/v1",
            reg,
            active.dispatch.get(&grant(project, agent)),
        )))
    }
    pub(super) fn withdraw_retired_rewards(&self, project: &str, retired: &[Id]) -> Result<()> {
        if retired.is_empty() {
            return Ok(());
        }
        let _guard = self.reward_gate.lock();
        let Some(mut session) = self.reward_session()? else {
            return Ok(());
        };
        if let Some(active) = &mut session.active {
            let before = active.grants.len();
            for agent in retired {
                let key = grant(project, agent);
                active.grants.remove(&key);
                active.dispatch.remove(&key);
            }
            if before != active.grants.len() {
                self.db.set_local(SESSION, &session)?;
            }
        }
        Ok(())
    }

    pub(super) fn reward_status(&self) -> Result<Value> {
        self.dashboard_reward_status(None)
    }

    pub(super) fn dashboard_reward_status(&self, selected: Option<&View>) -> Result<Value> {
        self.reward_status_at(selected, now)
    }

    fn reward_status_at(
        &self,
        selected: Option<&View>,
        clock: impl FnOnce() -> u64,
    ) -> Result<Value> {
        // Serialize the one-time transition with import, withdrawal and
        // revocation. Never write back a session fetched before the lock.
        let guard = self.reward_gate.lock();
        let Some(mut session) = self.reward_session()? else {
            return Ok(json!({"state":"unanswered"}));
        };
        if !session.enabled {
            return Ok(json!({"state":"disabled"}));
        }
        let at = clock();
        if let Some(a) = session.active.as_mut() {
            let c = &a.pairing.challenge.value;
            let device = self.db.identity().id();
            let mut status = json!({
                "state":"paired", "chain_id": c.chain_id, "address": c.address,
                "contract_wallet":c.contract.is_some(),
                "since": a.at, "assignments": a.grants.len(),
                "statement": statement::view(a,&device,at)?
            });
            if let Some(shares) = pool_statement::view(a, &device, at)? {
                status["pool_statement"] = shares;
            }
            let expired_account = !a.account_historical && status["statement"]["stale"] == true;
            let expired_pool = !a.pool_historical && status["pool_statement"]["stale"] == true;
            if expired_account || expired_pool {
                a.account_historical |= expired_account;
                a.pool_historical |= expired_pool;
                self.db.set_local(SESSION, &session)?;
            }
            drop(guard);
            if let Some(view) = selected
                && let Some(active) = session.active.as_ref()
                && let Some(grants) = self.project_grants(view, active)?
            {
                status["local_grants"] = json!({
                    "project":view.project, "device":grants.device,
                    "agents":grants.agents.into_values().collect::<Vec<_>>(),
                    "scheduler":grants.scheduler
                });
            }
            return Ok(status);
        }
        if let Some(p) = session.pending.filter(|p| at < p.value.expires_at) {
            return Ok(
                json!({"state":"pending","chain_id":p.value.chain_id,"address":p.value.address,
                "expires_at":p.value.expires_at, "contract_wallet":p.value.contract.is_some()}),
            );
        }
        Ok(json!({"state":"enabled"}))
    }

    pub(super) fn rewards(&self, request: RewardRequest) -> Result<Value> {
        use RewardRequest::*;
        if matches!(request, Status) {
            return self.reward_status();
        }
        // Historical evidence remains inspectable after revocation, retirement
        // or an account change. Never substitute a new wallet when exporting.
        if let Parts { project, candidate } = &request {
            return self.reward_parts(project, candidate);
        }
        if let Handoff {
            acknowledge_private: false,
            ..
        } = request
        {
            bail!("acknowledge sharing private operator and payment metadata first");
        }
        if let Receipt {
            project,
            candidate,
            agent,
            kind,
            contribution,
        }
        | Handoff {
            project,
            candidate,
            agent,
            kind,
            contribution,
            ..
        } = &request
        {
            let export = self.export_reward_receipt(
                project,
                candidate,
                agent,
                *kind,
                contribution.as_deref(),
            )?;
            return Ok(if matches!(request, Handoff { .. }) {
                serde_json::to_value(export)?
            } else {
                export.receipt()?
            });
        }
        let _serial = self.reward_gate.lock();
        // An explicitly disabled wallet can be reset even if an older
        // client cannot understand the optional session record.
        let mut session = if matches!(request, Disable) {
            Session::default()
        } else {
            self.reward_session()?.unwrap_or_default()
        };
        let device = self.db.identity();
        let at = now();
        let mut output = None;
        match request {
            Status | Parts { .. } | Receipt { .. } | Handoff { .. } => unreachable!(),
            Enable => session.enabled = true,
            Disable => {
                self.clear_fleet()?;
                session = Session::default();
            }
            Revoke => {
                ensure!(session.enabled, "rewards are disabled");
                self.clear_fleet()?;
                session.active = None;
                session.pending = None;
            }
            Challenge { chain_id, address } => {
                ensure!(session.enabled, "enable rewards first");
                ensure!(
                    session.active.is_none(),
                    "revoke the existing wallet pairing first"
                );
                let signed = pairing::Challenge::create(device, chain_id, &address, at)?;
                output = Some(serde_json::to_value(&signed)?);
                session.pending = Some(signed);
            }
            ContractChallenge { profile, expected } => {
                ensure!(session.enabled, "enable rewards first");
                ensure!(
                    session.active.is_none(),
                    "revoke the existing wallet pairing first"
                );
                let signed = pairing::Challenge::contract(device, *profile, &expected, at)?;
                output = Some(serde_json::to_value(&signed)?);
                session.pending = Some(signed);
            }
            Pair { response } => {
                ensure!(
                    session.enabled && session.active.is_none(),
                    "pairing is unavailable"
                );
                let expected = session
                    .pending
                    .as_ref()
                    .context("request a fresh pairing challenge")?;
                response.verify(expected, &device.id(), at)?;
                // A fresh rewards pairing must never inherit discovery from
                // a different account. Leave matching approvals in place.
                self.change_fleet_owner(expected.value.chain_id, &expected.value.address)?;
                session.pending = None;
                session.active = Some(Activation {
                    pairing: *response,
                    at,
                    grants: Map::new(),
                    dispatch: Map::new(),
                    statement: None,
                    pool_statement: None,
                    account_historical: false,
                    pool_historical: false,
                });
            }
            ImportStatement { statement, source } => {
                ensure!(session.enabled, "enable rewards first");
                let active = session
                    .active
                    .as_mut()
                    .context("pair the owner wallet first")?;
                statement::import(active, *statement, source, &device.id(), at)?;
            }
            ImportPoolStatement { statement } => {
                ensure!(session.enabled, "enable rewards first");
                let active = session
                    .active
                    .as_mut()
                    .context("pair the owner wallet first")?;
                pool_statement::import(active, *statement, &device.id(), at)?;
            }
            ForgetPoolStatement | ForgetStatement => {
                let active = session.active.as_mut().context("no active pairing")?;
                active.pool_statement = None;
                active.pool_historical = false;
                if matches!(request, ForgetStatement) {
                    active.statement = None;
                    active.account_historical = false;
                }
            }
            Registration { project, agent } => {
                output = Some(self.register_local(&mut session, project, agent, at)?);
            }
            Withdraw { project, agent } => {
                let active = session.active.as_mut().context("no active pairing")?;
                let key = grant(&project, &agent);
                active
                    .grants
                    .remove(&key)
                    .context("no grant for this agent")?;
                active.dispatch.remove(&key);
            }
        }
        self.db.set_local(SESSION, &session)?;
        drop(_serial);
        self.expire_farm();
        self.bump("");
        match output {
            Some(value) => Ok(value),
            None => self.reward_status(),
        }
    }
}

impl Runtime {
    pub(super) fn public_pairing(&self) -> Result<Id> {
        let active = self
            .reward_session()?
            .filter(|s| s.enabled)
            .and_then(|s| s.active)
            .context("pair a private test wallet before authorizing paid public work")?;
        let c = &active.pairing.challenge;
        check_private_chain(c.value.chain_id)?;
        ensure!(
            active.at <= now() && c.value.device == self.db.identity().id(),
            "wallet pairing changed"
        );
        Ok(c.hash())
    }

    // Caller holds the reward gate until the enrollment and its durable
    // payment hold commit together. This does not send a wallet transaction.
    pub(super) fn public_registration(
        &self,
        project: &str,
        agent: &str,
        expected: &str,
    ) -> Result<(&'static str, Value)> {
        let mut session = self
            .reward_session()?
            .context("reward session unavailable")?;
        let active = session
            .active
            .as_ref()
            .context("pair the receiving wallet first")?;
        ensure!(
            agent != "device"
                && active.pairing.challenge.hash() == expected
                && !active.grants.contains_key(&grant(project, agent)),
            "public reward enrollment changed"
        );
        self.register_local(&mut session, project.into(), agent.into(), now())?;
        Ok((SESSION, serde_json::to_value(session)?))
    }

    fn register_local(
        &self,
        session: &mut Session,
        project: Id,
        agent: Id,
        at: u64,
    ) -> Result<Value> {
        let device = self.db.identity();
        ensure!(session.enabled, "enable rewards first");
        let active = session
            .active
            .as_mut()
            .context("pair the owner wallet first")?;
        let v = self.access(&project)?;
        let policy = self.db.charter(&project)?;
        policy.current().execution_grant(&device.id(), at)?;
        ensure!(v.epoch == policy.current().epoch, "project policy changed");
        let (kind, account) = if agent == "device" {
            ("device", device.id())
        } else {
            let worker = v.agents.get(&agent).context("unknown agent")?;
            ensure!(
                !v.retired_agents.contains_key(&agent)
                    && !incarnation::Registry::load(&self.db)?.retired(&agent),
                "retired agents cannot be registered"
            );
            ensure!(
                worker.node == device.id() && !worker.capabilities.is_empty(),
                "only a participating agent belonging to this device can be registered"
            );
            ("agent", agent.clone())
        };
        ensure!(at >= active.at, "device clock moved before pairing");
        let scope = v.contribution_scope();
        let key = grant(&project, &agent);
        active.dispatch.entry(key.clone()).or_insert_with(id);
        let c = &active.pairing.challenge.value;
        let machine = self.machine.lock().node().to_owned();
        let registration = active
            .grants
            .entry(key)
            .or_insert_with(|| self::Registration {
                version: 1,
                chain_id: c.chain_id,
                device: c.device.clone(),
                address: c.address.clone(),
                node: device.local_commitment("private-node/v1", &(c.chain_id, &machine)),
                agent: device.local_commitment("private-agent/v1", &(c.chain_id, &machine, &agent)),
                activation: active.pairing.challenge.hash(),
                activated_at: at,
                project: scope.clone(),
                participant: digest(&("contribution/participant/v1", &scope, &account)),
                worker: kind.to_owned(),
            });
        Ok(serde_json::to_value(
            device.sign(REGISTRATION, registration),
        )?)
    }
}
