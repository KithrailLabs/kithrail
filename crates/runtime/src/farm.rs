//! A local scheduler can propose one narrowly scoped opportunity at a time
//! per objective. Core runs every ordinary project independently of this
//! optional file protocol. No provider grant or payment can be added here.
use super::*;
use kithrail_identity::Signed;
use kithrail_providers::Payment;
use std::time::Instant;

mod accepted;
pub mod files;
mod hold;
mod inbox;
mod pin;
mod planning;
pub(crate) mod public;
pub use pin::Choice;

#[cfg(test)]
mod tests;

const DOMAIN: &str = "kithrail/farm-dispatch/v1";
const KEY: &str = "private-farm/conditions/v1";
const MAX_PENDING: usize = 128;
const MAX_RECEIPTS: usize = 4096;

/// A public binding discloses the base scope. Dispatch must use the narrower
/// permit, derived from that same checked scope, whenever a listing applies.
struct CheckedScope {
    base: Id,
    public_permit: Option<Id>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Implement,
    Review,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Personal,
    Volunteer,
    Reward,
    Funded,
}

/// Fixed order shared with the offline permit verifier. A typed inspection
/// avoids signing an arbitrary request, extension field or JSON map.
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Inspection {
    pub version: u16,
    pub signer: Id,
    pub device: Id,
    pub project: Id,
    pub objective: Id,
    pub agent: Id,
    pub scope: Id,
    pub kind: Kind,
    pub mode: Mode,
}

impl Kind {
    fn skill(self) -> &'static str {
        match self {
            Self::Implement => "implement",
            Self::Review => "review",
        }
    }
    fn accepts(self, job: &Job) -> bool {
        matches!(
            (self, &job.op),
            (Self::Implement, Operation::Implement { .. })
                | (Self::Review, Operation::Review { .. })
        )
    }
}

// Field order is part of the signed protocol. Keep the independent scheduler
// implementation compatible through the private cross-repository fixture.
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Permit {
    version: u16,
    signer: Id,
    device: Id,
    project: Id,
    objective: Id,
    agent: Id,
    scope: Id,
    kind: Kind,
    mode: Mode,
    issued_at: u64,
    expires_at: u64,
    nonce: Id,
}
impl Permit {
    pub fn nonce(&self) -> &str {
        &self.nonce
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum Request {
    Status,
    Health,
    Authorize {
        project: Id,
        signer: Id,
        hours: u16,
        mode: Mode,
    },
    Pin {
        choice: Choice,
        approval: Option<Id>,
    },
    Revoke {
        project: Id,
    },
    Inspect {
        project: Id,
        objective: Id,
        agent: Id,
        kind: Kind,
        mode: Mode,
        #[serde(default)]
        binding: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        objective_witness: bool,
        /// Local preflight only. This does not change the signed inspection.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        guided_delivery: bool,
    },
    Accepted {
        inspection: Box<Inspection>,
    },
    Submit {
        permit: Box<Signed<Permit>>,
    },
    Stop {
        id: Id,
    },
    #[serde(rename = "hold")]
    HoldObjective {
        project: Id,
        objective: Id,
        revision: u32,
        mode: Mode,
        approval: Option<Id>,
    },
    /// A distinct request keeps older daemons from silently submitting
    /// an unrestricted objective when they don't support this operation.
    CreateHeld {
        draft: Box<hold::Draft>,
        approval: Option<Id>,
    },
    PlanHeld {
        project: Id,
        objective: Id,
        expected: Id,
        approval: Option<Id>,
    },
    Release {
        project: Id,
        objective: Id,
        expected: Id,
        acknowledge_unpaid: bool,
    },
}

#[derive(Default, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Conditions {
    /// An objective can be held before any lease. Expiry or interruption
    /// cannot silently convert it to ordinary work, even after a restart.
    holds: Map<Hold>,
    used: Map<u64>,
    clock: u64,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Hold {
    project: Id,
    objective: Id,
    mode: Mode,
    // Old encrypted profiles had no revision. They still require a fresh
    // explicit confirmation before dropping any payment condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<Id>,
}

#[derive(Clone)]
struct Grant {
    signer: Id,
    mode: Mode,
    activated: u64,
    expires_at: u64,
    token: Id,
    // Rotate the inspected scope of only the affected objective when the
    // owner changes its conditions. Discarded with this short-lived grant.
    objective_tokens: Map<Id>,
    // Only for distinguishing a first permit still in transit from one
    // withdrawn on this grant. Never used to admit or authorize work.
    stopped: std::collections::BTreeSet<Id>,
    deadline: Instant,
    reviewed: Option<Id>,
    inbox: Option<inbox::Session>,
}

impl Grant {
    fn authorization(&self, objective: &str) -> &Id {
        self.objective_tokens.get(objective).unwrap_or(&self.token)
    }
}

#[derive(Clone)]
struct Active {
    permit: Permit,
    tasks: std::collections::BTreeSet<Id>,
    deadline: Instant,
}

#[derive(Default, Clone)]
pub(super) struct Queue {
    conditions: Conditions,
    public: public::Public,
    device: Id,
    grants: Map<Grant>,
    preview: Option<pin::Preview>,
    folders: std::collections::BTreeSet<Id>,
    active: Map<Active>,
    /// Latest sampled wall time while these short-lived grants were live.
    /// Stored nonce receipts keep their separate durable lower bound.
    observed: u64,
    pub(super) revision: u64,
}

fn target(project: &str, objective: &str) -> Id {
    digest(&("farm-target/v1", project, objective))
}

fn job_objective<'a>(v: &'a View, job: &'a Job) -> Option<&'a str> {
    match &job.op {
        Operation::Plan { objective, .. } => Some(objective),
        _ => Some(&v.tasks.get(job.task.as_ref()?)?.objective),
    }
}

fn provider_running(state: &Inner, v: &View, objective: &str) -> bool {
    state.jobs.values().any(|j| {
        j.project == v.project && j.provider.is_some() && job_objective(v, j) == Some(objective)
    })
}

// Core attests every task in the current revision together. A project-only
// delivery receipt covers one task, even if the worker has just one role.
fn check_delivery_plan(v: &View, goal: &Objective, brief: &ObjectiveBrief, at: u64) -> Result<()> {
    let mut tasks = v
        .tasks
        .values()
        .filter(|t| t.objective == goal.id && t.revision == goal.revision);
    let task = tasks.next().context("plan the funded objective first")?;
    ensure!(
        tasks.next().is_none(),
        "guided funded delivery covers exactly one task in the current revision. Use a single-task objective before reserving funds"
    );
    ensure!(
        !matches!(
            v.state(task, at),
            State::Blocked | State::Cancelled | State::Completed | State::Superseded
        ),
        "resolve the blocked or inactive task before reserving funds"
    );
    // The brief already requires four groups. High and reserved risk add
    // a third reviewer alongside the author, validator and two reviewers.
    if task.work.risk != Risk::Routine {
        ensure!(
            brief
                .operators
                .values()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                >= 5,
            "guided delivery for this risk needs at least five independent operator groups"
        );
    }
    Ok(())
}

// Cancellation can arrive before a lease does. A project inbox does not
// confer authority to reserve a nonce in another project's name.
fn pending_stop(project: &str, nonce: &str) -> Id {
    // A bare 64-character permit nonce cannot collide with this key.
    format!("stop/{}", digest(&("farm-project-stop/v1", project, nonce)))
}

fn hash(value: &str) -> bool {
    valid_hash(value) && value.bytes().any(|c| c != b'0')
}

impl Queue {
    pub(super) fn load(db: &Store) -> Result<Self> {
        Ok(Self {
            conditions: db.local(KEY)?.unwrap_or_default(),
            public: public::Public::load(db)?,
            device: db.identity().id(),
            folders: db.local(inbox::INDEX)?.unwrap_or_default(),
            ..Default::default()
        })
    }
    fn release_revision(&self, hold: &Hold) -> Id {
        digest(&("farm-release/v1", &self.device, hold))
    }
    fn grant(&self, project: &str, at: u64) -> Result<&Grant> {
        self.check_time(at)?;
        self.grants
            .get(project)
            .filter(|g| at >= g.activated && at < g.expires_at && Instant::now() < g.deadline)
            .context("authorize a local scheduler for this project first")
    }
    fn check_time(&self, at: u64) -> Result<()> {
        ensure!(
            at >= self.conditions.clock.max(self.observed),
            "local clock moved backwards. Check the system clock before authorizing farming again"
        );
        Ok(())
    }
    fn lease(&self, key: &str, at: u64) -> Option<&Permit> {
        let active = self.active.get(key)?;
        let p = &active.permit;
        let grant = self.grant(&p.project, at).ok()?;
        (p.signer == grant.signer
            && p.mode == grant.mode
            && at >= p.issued_at
            && at < p.expires_at
            && Instant::now() < active.deadline)
            .then_some(p)
    }
    pub(super) fn held(&self, v: &View, job: &Job) -> Option<Id> {
        if self.conditions.holds.is_empty() {
            return None;
        }
        let key = target(&job.project, job_objective(v, job)?);
        self.conditions.holds.contains_key(&key).then_some(key)
    }
    pub(super) fn accepts(&self, v: &View, job: &Job) -> bool {
        if !self.public.allows(v, job)
            || self.public.scheduled(&v.project) && self.held(v, job).is_none()
        {
            return false;
        }
        if job.provider.is_none() {
            return true;
        }
        let Some(key) = self.held(v, job) else {
            return true;
        };
        self.lease(&key, now()).is_some_and(|p| {
            p.kind.accepts(job)
                && job.agent.as_ref() == Some(&p.agent)
                && job.provider.as_ref().is_some_and(|provider| {
                    let b = provider.binding();
                    matches!(&b.endpoint, Endpoint::Local { .. })
                        && matches!(b.payment, Payment::Free)
                })
        })
    }
    pub(super) fn excludes_issuance(&self, v: &View, job: &Job) -> bool {
        if self.public.paid(&v.project) == Some(false) {
            return true;
        }
        self.held(v, job).is_some_and(|key| {
            self.lease(&key, now()).is_none_or(|p| {
                p.mode != Mode::Reward
                    || !p.kind.accepts(job)
                    || job.agent.as_ref() != Some(&p.agent)
            })
        })
    }
    fn prune(&mut self, at: u64) -> Result<()> {
        self.check_time(at)?;
        self.conditions.clock = at;
        self.conditions.used.retain(|_, until| *until > at);
        ensure!(
            self.conditions.used.len() < MAX_RECEIPTS,
            "pending permit limit reached"
        );
        Ok(())
    }

    pub(super) fn status(&self) -> Value {
        let at = now();
        let leases = self
            .active
            .keys()
            .filter_map(|key| self.lease(key, at))
            .map(|p| {
                json!({"id":p.nonce,"project":p.project,"objective":p.objective,"agent":p.agent,
                "kind":p.kind,"mode":p.mode,"expires_at":p.expires_at})
            })
            .collect::<Vec<_>>();
        let grants = self
            .grants
            .iter()
            .filter(|(k, _)| self.grant(k, at).is_ok())
            .map(|(project, g)| {
                json!({"project":project,"signer":g.signer,"mode":g.mode,
                "expires_at":g.expires_at,"inbox":g.inbox.as_ref().map(inbox::Session::public)})
            })
            .collect::<Vec<_>>();
        let holds=self.conditions.holds.iter().map(|(key,h)|{
            let expected=(!self.active.contains_key(key)).then(|| self.release_revision(h));
            json!({"project":h.project,"objective":h.objective,"mode":h.mode,"expected":expected})
        }).collect::<Vec<_>>();
        let mut status = json!({"active":leases,"grants":grants,"holds":holds});
        if let Err(problem) = self.check_time(at) {
            status["clock_hold"] = json!(problem.to_string());
        }
        status
    }
}

impl Inner {
    fn expire_farm_grants(&mut self, at: u64) -> bool {
        if self.farm.grants.is_empty() {
            return false;
        }
        // A backward wall clock must invalidate the entire active scope,
        // even if it remains inside a permit's original time interval.
        // Restoration of the clock alone never restores this authority.
        if self.farm.check_time(at).is_err() {
            self.end_all_farming();
            return true;
        }
        self.farm.observed = at;
        let expired = self
            .farm
            .grants
            .keys()
            .filter(|project| self.farm.grant(project, at).is_err())
            .cloned()
            .collect::<Vec<_>>();
        for project in &expired {
            self.revoke_farm(project);
        }
        !expired.is_empty()
    }

    pub(super) fn end_all_farming(&mut self) {
        self.farm.preview = None;
        let keys = self.farm.grants.keys().cloned().collect::<Vec<_>>();
        for project in keys {
            self.revoke_farm(&project);
        }
    }
    fn cancel_farm(&mut self, key: &str) {
        if let Some(active) = self.farm.active.remove(key) {
            let p = active.permit;
            if p.mode == Mode::Funded
                && let Some(grant) = self.farm.grants.get_mut(&p.project)
            {
                grant.stopped.insert(key.into());
            }
            for job in self.jobs.values() {
                if job.project == p.project
                    && job.agent.as_ref() == Some(&p.agent)
                    && p.kind.accepts(job)
                {
                    // A worker can have several jobs on a project. Only the
                    // admitted task IDs may be interrupted by this scheduler.
                    if job
                        .task
                        .as_ref()
                        .is_some_and(|task| active.tasks.contains(task))
                    {
                        job.token.cancel();
                    }
                }
            }
            self.farm.revision += 1;
        }
    }
    fn revoke_farm(&mut self, project: &str) {
        self.farm.preview = None;
        self.farm.grants.remove(project);
        let keys = self
            .farm
            .active
            .iter()
            .filter(|(_, a)| a.permit.project == project)
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        for key in keys {
            self.cancel_farm(&key);
        }
        self.farm.revision += 1;
    }
}

impl Runtime {
    fn farm_scope(
        &self,
        state: &Inner,
        v: &View,
        objective: &str,
        agent: &str,
        kind: Kind,
        mode: Mode,
    ) -> Result<Id> {
        let scope = self.checked_farm_scope(state, v, objective, agent, kind, mode)?;
        Ok(scope.public_permit.unwrap_or(scope.base))
    }

    fn base_farm_scope(
        &self,
        state: &Inner,
        v: &View,
        objective: &str,
        agent: &str,
        kind: Kind,
        mode: Mode,
    ) -> Result<Id> {
        let at = now();
        let grant = state.farm.grant(&v.project, at)?;
        ensure!(
            grant.mode == mode
                && state
                    .farm
                    .conditions
                    .holds
                    .get(&target(&v.project, objective))
                    .is_none_or(|h| h.mode == mode),
            "this authorization does not allow switching payment modes"
        );
        let me = self.db.identity().id();
        let policy = self.db.charter(&v.project)?;
        let member = policy.current().execution_grant(&me, at)?;
        if let Some(reviewed) = &grant.reviewed {
            self.check_pin(v, grant.mode, reviewed)?;
        }
        ensure!(
            policy.current().epoch == v.epoch && !v.paused && state.offer.is_none(),
            "project paused or changed, or a volunteer offer is active"
        );
        ensure!(
            state.settings.contribution.enabled && state.focus.policy.projects.includes(&v.project),
            "this project is outside current contribution settings"
        );
        ensure!(
            state.sampled_at != 0 && state.fresh_reading(at),
            "a fresh hardware sample is required"
        );
        ensure!(
            self.db.compute_available()?,
            "the device cannot reserve compute. Check the electricity allowance and clock"
        );
        if let Some(reason) = state.settings.contribution.blocked(&state.health, at, true) {
            bail!(reason);
        }
        let objective = v.objectives.get(objective).context("unknown objective")?;
        ensure!(
            objective.planned
                && v.goal_problem(objective).is_none()
                && v.tasks.values().any(|t| t.objective == objective.id
                    && t.revision == objective.revision
                    && !t.cancelled
                    && t.accepted.is_none()),
            "an outstanding planned objective is required"
        );
        let assignment = state
            .settings
            .projects
            .get(&v.project)
            .filter(|a| a.covers(v))
            .context("project access is not current")?;
        let b = state
            .settings
            .bindings
            .values()
            .find(|b| workflow::identity(&me, b) == agent)
            .context("unknown worker on this computer")?;
        ensure!(
            matches!(&b.endpoint, Endpoint::Local { .. })
                && matches!(b.payment, Payment::Free)
                && workflow::permitted(&state.settings, v, b)
                && state.adapters.contains_key(&b.id)
                && workflow::registered(v, assignment, b, agent)
                    .is_some_and(|a| a.capabilities.contains(kind.skill()))
                && (kind != Kind::Review || member.trusted),
            "requires an authorized, active, free local worker for this role"
        );
        if kind == Kind::Review {
            self.check_review_dispatch(v, b, state.settings.max_tokens)?;
        }
        let activation = match mode {
            Mode::Reward | Mode::Funded => {
                Some(self.farm_activation(&v.project, agent, &v.contribution_scope())?)
            }
            Mode::Volunteer | Mode::Personal => None,
        };
        // Bind the planned task set as well as the instruction revision.
        let tasks = v
            .tasks
            .values()
            .filter(|t| t.objective == objective.id && t.revision == objective.revision)
            .map(|t| (&t.id, &t.work))
            .collect::<Vec<_>>();
        let scope = digest(&(
            "farm-authorization/v1",
            grant.authorization(&objective.id),
            policy.head(),
            digest(&v.spec),
            objective,
            v.goals.get(&objective.id),
            tasks,
            assignment,
            b,
            agent,
            kind,
            mode,
            activation,
        ));
        // A reviewer's grant can expire without a new charter. Such a
        // change must invalidate an issued objective witness and its lease.
        if mode == Mode::Reward
            && kind == Kind::Implement
            && policy.current().public_reviews.is_some()
        {
            let brief = self.objective_brief(v, &policy, objective)?;
            return Ok(digest(&(
                "farm-independent-implementation/v1",
                scope,
                &brief,
            )));
        }
        Ok(scope)
    }

    fn farm_valid(&self, state: &Inner, key: &str, at: u64) -> bool {
        let Some(permit) = state.farm.lease(key, at) else {
            return false;
        };
        self.access(&permit.project)
            .and_then(|v| {
                self.farm_scope(
                    state,
                    &v,
                    &permit.objective,
                    &permit.agent,
                    permit.kind,
                    permit.mode,
                )
            })
            .is_ok_and(|scope| scope == permit.scope)
    }

    pub(super) fn check_farm_job(&self, state: &Inner, v: &View, job: &Job) -> Result<()> {
        self.check_public_job(state, v, job)?;
        if job.provider.is_none() {
            return Ok(());
        }
        if let Some(key) = state.farm.held(v, job) {
            ensure!(
                state.farm.accepts(v, job) && self.farm_valid(state, &key, now()),
                "reward-conditioned assignment is no longer active"
            );
        }
        Ok(())
    }

    pub(super) fn expire_farm(&self) {
        let mut state = self.state.lock();
        self.expire_public(&mut state);
        // Timestamp inside the lock. Another observer may have already
        // advanced the queue's lower bound while this caller was waiting.
        let at = now();
        let changed = state.expire_farm_grants(at);
        let expired = state
            .farm
            .active
            .keys()
            .filter(|k| !self.farm_valid(&state, k, at))
            .cloned()
            .collect::<Vec<_>>();
        if changed || !expired.is_empty() {
            for k in expired {
                state.cancel_farm(&k);
            }
            self.bump("");
        }
    }

    pub(super) fn farm_request(&self, request: Request) -> Result<Value> {
        self.farm_exchange(request, None)
    }

    fn farm_exchange(&self, request: Request, session: Option<(&str, &str)>) -> Result<Value> {
        use Request::*;
        // An acceptance sample validates the live state without servicing
        // the scheduler, advancing its clock or cancelling other work.
        if !matches!(request, Accepted { .. }) {
            self.expire_farm();
        }
        let mut state = self.state.lock();
        let at = now();
        if let Some((project, folder)) = session {
            self.check_inbox(&state, project, folder, &request, at)?;
        }
        let result = match request {
            Status => return Ok(state.farm.status()),
            Accepted { inspection } => return self.accepted_funding(&state, &inspection),
            Health => {
                let h = &state.health;
                let policy = &state.settings.contribution;
                return Ok(serde_json::to_value(files::Health {
                    sampled_at: state.sampled_at,
                    enabled: state.farm.check_time(at).is_ok()
                        && state.sampled_at != 0
                        && state.fresh_reading(at)
                        && state.offer.is_none()
                        && self.db.compute_available()?
                        && !self.stop.is_cancelled()
                        && policy.slots > 0
                        && policy.blocked(h, at, true).is_none(),
                    cpu_pct: h.cpu_pct,
                    gpu_pct: h.gpu_pct,
                    free_mib: h.free_mib,
                    idle_secs: h.idle_secs,
                    on_ac: h.on_ac,
                    hot: h.hot,
                    memory_pressure: h.memory_pressure,
                    thermal_pending: h.thermal_pending,
                    headless: cfg!(target_os = "linux") && policy.headless,
                })?);
            }
            Pin { choice, approval } => self.pin_farm(&mut state, choice, approval, at)?,
            Authorize {
                project,
                signer,
                hours,
                mode,
            } => {
                let choice = Choice {
                    project,
                    signer,
                    hours,
                    mode,
                    watch: false,
                };
                self.check_scheduler(&state, &choice, at)?;
                state.install_scheduler(choice, None, None, at)
            }
            Revoke { project } => {
                if state.farm.public.scheduled(&project) {
                    drop(state);
                    return self.public_work(public::Request::Revoke {
                        project: Some(project),
                    });
                }
                state.revoke_farm(&project);
                state.farm.status()
            }
            Inspect {
                project,
                objective,
                agent,
                kind,
                mode,
                binding,
                objective_witness,
                guided_delivery,
            } => {
                ensure!(
                    !guided_delivery
                        || (binding
                            && mode == Mode::Funded
                            && matches!(kind, Kind::Implement | Kind::Review)),
                    "guided delivery requires a funded implementation or review with a payment binding"
                );
                ensure!(
                    !objective_witness
                        || (binding && mode == Mode::Reward && kind == Kind::Implement),
                    "an independent objective witness requires a reward implementation and payment binding"
                );
                // Keep the same activated wallet throughout scope calculation
                // and signing. Never assume an earlier inspection is current.
                let _reward = if binding {
                    ensure!(
                        matches!(mode, Mode::Reward | Mode::Funded),
                        "personal and volunteer work has no payment binding"
                    );
                    Some(
                        self.reward_gate
                            .try_lock()
                            .context("reward status is being updated. Retry inspection")?,
                    )
                } else {
                    None
                };
                let before = (objective_witness || guided_delivery)
                    .then(|| self.db.record_ids(&project))
                    .transpose()?;
                let v = self.access(&project)?;
                let scope = self.farm_scope(&state, &v, &objective, &agent, kind, mode)?;
                let grant = state.farm.grant(&project, at)?;
                let brief = if let Some(before) = before {
                    let charter = self.db.charter(&project)?;
                    let goal = v.objectives.get(&objective).context("unknown objective")?;
                    let brief = self.objective_brief(&v, &charter, goal)?;
                    if guided_delivery {
                        check_delivery_plan(&v, goal, &brief, at)?;
                    }
                    ensure!(
                        scope == self.farm_scope(&state, &v, &objective, &agent, kind, mode)?
                            && before == self.db.record_ids(&project)?
                            && charter.head() == self.db.charter(&project)?.head()
                            && self.db.pending(&project)? == 0,
                        "objective or review authority changed during inspection. Refresh the request"
                    );
                    // A funded worker must be able to attest the objective later.
                    // Only reward implementations export a signed witness now.
                    objective_witness.then_some(brief)
                } else {
                    None
                };
                let inspect = Inspection {
                    version: 1,
                    signer: grant.signer.clone(),
                    device: self.db.identity().id(),
                    project,
                    objective,
                    agent,
                    scope,
                    kind,
                    mode,
                };
                return if binding {
                    self.farm_binding(inspect, grant.expires_at, brief.as_ref())
                } else {
                    Ok(serde_json::to_value(inspect)?)
                };
            }
            Submit { permit } => {
                let p = &permit.value;
                ensure!(
                    state
                        .farm
                        .public
                        .deadline_for(&p.project)
                        .is_none_or(|until| p.expires_at <= until),
                    "permit exceeds the public task's expiration"
                );
                let grant = state.farm.grant(&p.project, at)?;
                ensure!(
                    p.version == 1
                        && p.device == self.db.identity().id()
                        && p.signer == grant.signer
                        && hash(&p.agent)
                        && hash(&p.nonce)
                        && hash(&p.scope)
                        && p.issued_at >= grant.activated
                        && p.issued_at <= at
                        && p.expires_at > at
                        && p.expires_at <= grant.expires_at
                        && p.expires_at - p.issued_at <= 3600,
                    "stale, foreign or excessive permit"
                );
                permit.verify(DOMAIN, &grant.signer)?;
                let v = self.access(&p.project)?;
                ensure!(
                    p.scope
                        == self.farm_scope(&state, &v, &p.objective, &p.agent, p.kind, p.mode)?,
                    "refresh the worker and objective authorization"
                );
                let key = target(&p.project, &p.objective);
                if let Some(prior) = state.farm.lease(&key, at) {
                    ensure!(
                        prior.scope == p.scope
                            && prior.issued_at <= p.issued_at
                            && prior.expires_at < p.expires_at,
                        "stop the earlier permit before changing an active assignment"
                    );
                } else {
                    ensure!(
                        !provider_running(&state, &v, &p.objective),
                        "work already started on this objective. Enrollment is prospective only"
                    );
                }
                let mut next = state.farm.clone();
                next.prune(at)?;
                ensure!(
                    !next.conditions.used.contains_key(&p.nonce)
                        && !next
                            .conditions
                            .used
                            .contains_key(&pending_stop(&p.project, &p.nonce)),
                    "permit already consumed or stopped"
                );
                ensure!(
                    next.conditions.holds.contains_key(&key)
                        || next.conditions.holds.len() < MAX_PENDING,
                    "too many conditioned objectives"
                );
                next.conditions.used.insert(p.nonce.clone(), p.expires_at);
                next.conditions.holds.insert(
                    key.clone(),
                    Hold {
                        project: p.project.clone(),
                        objective: p.objective.clone(),
                        mode: p.mode,
                        revision: Some(digest(&("farm-accepted-lease/v1", p))),
                    },
                );
                let tasks = v
                    .tasks
                    .values()
                    .filter(|t| t.objective == p.objective)
                    .map(|t| t.id.clone())
                    .collect();
                next.active.insert(
                    key,
                    Active {
                        permit: p.clone(),
                        tasks,
                        deadline: Instant::now() + Duration::from_secs(p.expires_at - at),
                    },
                );
                next.revision += 1;
                self.db
                    .compare_set_local(KEY, &state.farm.conditions, &next.conditions)?;
                state.farm = next;
                json!({"id":p.nonce,"state":"queued","expires_at":p.expires_at})
            }
            Stop { id } => {
                ensure!(hash(&id), "invalid permit ID");
                // Stop-before-delivery is idempotent and closes that nonce
                // through the maximum remaining lifetime of a delayed lease.
                let key = state
                    .farm
                    .active
                    .iter()
                    .find(|(_, a)| a.permit.nonce == id)
                    .map(|(k, _)| k.clone());
                if let Some(key) = key {
                    state.cancel_farm(&key);
                }
                let mark = session
                    .map(|(project, _)| pending_stop(project, &id))
                    .unwrap_or_else(|| id.clone());
                if !state.farm.conditions.used.contains_key(&id)
                    && !state.farm.conditions.used.contains_key(&mark)
                {
                    let mut next = state.farm.clone();
                    next.prune(at)?;
                    next.conditions.used.insert(mark, at + 3600);
                    self.db
                        .compare_set_local(KEY, &state.farm.conditions, &next.conditions)?;
                    state.farm = next;
                }
                json!({"id":id,"state":"stopped"})
            }
            HoldObjective {
                project,
                objective,
                revision,
                mode,
                approval,
            } => {
                let selection = hold::Selection {
                    project,
                    objective,
                    revision,
                    mode,
                };
                selection.apply(self, &mut state, approval, at)?
            }
            CreateHeld { draft, approval } => {
                let project = draft.project.clone();
                let result = draft.apply(self, &mut state, approval, at)?;
                drop(state);
                if result["applied"] == true {
                    self.bump(&project);
                }
                return Ok(result);
            }
            PlanHeld {
                project,
                objective,
                expected,
                approval,
            } => {
                return self.plan_held(
                    &state.farm,
                    &project,
                    &objective,
                    &expected,
                    approval.as_deref(),
                );
            }
            Release {
                project,
                objective,
                expected,
                acknowledge_unpaid,
            } => {
                let key = target(&project, &objective);
                ensure!(
                    state.farm.public.paid(&project).is_none()
                        && acknowledge_unpaid
                        && !state.farm.active.contains_key(&key),
                    "stop this permit and explicitly authorize ordinary work first"
                );
                let hold = state
                    .farm
                    .conditions
                    .holds
                    .get(&key)
                    .context("no held objective")?;
                ensure!(
                    state.farm.release_revision(hold) == expected,
                    "the payment hold changed. Review farm status before allowing unpaid work"
                );
                let mut next = state.farm.clone();
                next.conditions.holds.remove(&key);
                if let Some(grant) = next.grants.get_mut(&project) {
                    grant.stopped.remove(&key);
                    grant.objective_tokens.insert(objective, id());
                }
                next.revision += 1;
                self.db
                    .compare_set_local(KEY, &state.farm.conditions, &next.conditions)?;
                state.farm = next;
                state.farm.status()
            }
        };
        drop(state);
        self.bump("");
        Ok(result)
    }
}
