use super::*;
use kithrail_providers::{Binding, Payment};
use kithrail_scheduler::{Capacity, DispatchRank, ProjectHistory, WorkStep, can_review};
use std::collections::BTreeSet;

pub(super) mod load_retry;
pub(super) mod review_retry;
pub(super) mod setup;

pub(super) const READ_ONLY_CHECKOUT: &str = "All repositories are read-only. To allow changes, select writable paths in Projects and approve the updated specification on this computer.";

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Operation {
    Baseline,
    Benchmark { review: bool, automatic: bool },
    BenchmarkEdits { automatic: bool },
    Connect,
    Plan { objective: Id, revision: u32 },
    Implement { attempt: Id, score: u32 },
    Validate { candidate: Id },
    Reproduce { candidate: Id },
    Review { candidate: Id },
    Publish { candidate: Id },
    Assist { message: Id },
    Discover { basis: Id },
}
impl Operation {
    pub(crate) fn idle_benchmark(&self) -> bool {
        matches!(
            self,
            Self::Benchmark {
                automatic: true,
                ..
            } | Self::BenchmarkEdits { automatic: true }
        )
    }

    fn automatic_guest(&self) -> bool {
        match self {
            Self::Plan { .. }
            | Self::Implement { .. }
            | Self::Validate { .. }
            | Self::Reproduce { .. }
            | Self::Review { .. }
            | Self::Assist { .. }
            | Self::Discover { .. } => true,
            // A requested baseline is interactive. Local benchmarks and
            // model connections keep the inference activity policy.
            Self::Baseline
            | Self::Benchmark { .. }
            | Self::BenchmarkEdits { .. }
            | Self::Connect
            | Self::Publish { .. } => false,
        }
    }
}
#[derive(Clone)]
pub(crate) struct Job {
    pub key: Id,
    pub project: Id,
    pub agent: Option<Id>,
    pub task: Option<Id>,
    pub spec: Id,
    pub epoch: u64,
    pub start: u64,
    pub op: Operation,
    pub token: CancellationToken,
    pub provider: Option<Arc<dyn Provider>>,
}
/// Count the provider across the whole node, including jobs still shutting
/// down. A non-agent validation, baseline or publication has no provider.
pub(crate) fn provider_full(
    running: &Map<Job>,
    rules: &kithrail_inference::Contribution,
    provider: &str,
) -> bool {
    let limit = usize::from(rules.provider_slots.limit(provider));
    running
        .values()
        .filter(|job| job.provider_kind() == Some(provider))
        .take(limit)
        .count()
        >= limit
}

pub(crate) const PROVIDER_PAUSED: &str = "New jobs paused for this provider in Agent limits";

pub(crate) fn binding_hold(
    running: &Map<Job>,
    rules: &kithrail_inference::Contribution,
    binding: &Binding,
) -> Option<&'static str> {
    if rules.provider_slots.paused(binding.endpoint.kind()) {
        Some(PROVIDER_PAUSED)
    } else if running
        .values()
        .any(|j| j.binding_id() == Some(binding.id.as_str()))
    {
        Some("Worker busy")
    } else if let Payment::HardCap { account, .. } = &binding.payment
        && running.values().any(|job| {
            job.provider.as_ref().is_some_and(|provider| {
                provider.binding().payment.account() == Some(account.as_str())
            })
        })
    {
        // A single statement reserves the remaining hard cap. Don't start
        // another task only to lose its attempt at the reservation step.
        Some("Metered account in use")
    } else if provider_full(running, rules, binding.endpoint.kind()) {
        Some("Provider at its agent limit")
    } else {
        None
    }
}

/// A gate describes the candidate's evidence, even after its task closes.
/// Check task scope separately before offering more work on that evidence.
/// Derive state lazily so dispatch can skip historical rounds cheaply.
pub(super) fn active_candidate(
    task: &Task,
    candidate: &Candidate,
    state: impl FnOnce() -> State,
) -> bool {
    task.id == candidate.task
        && task.round == candidate.round
        && !matches!(
            state(),
            State::Completed | State::Cancelled | State::Blocked | State::Superseded
        )
}

pub(crate) fn review_full(running: &Map<Job>, candidate: &str, remaining: usize) -> bool {
    let limit = remaining.min(2);
    running
        .values()
        .filter(|j| matches!(&j.op, Operation::Review {candidate: id} if id == candidate))
        .take(limit)
        .count()
        >= limit
}

// Project, task, then the prospective coauthor. Never use a different
// helper's forecast when a full slot or a billing rule changes the pick.
type AssistanceShortfalls = Map<Map<Map<kithrail_scheduler::ReviewPath>>>;

pub(super) fn assistance_notice(job: &Job, shortfalls: &AssistanceShortfalls) -> Option<String> {
    if !matches!(job.op, Operation::Assist { .. }) {
        return None;
    }
    let path = shortfalls
        .get(&job.project)?
        .get(job.task.as_ref()?)?
        .get(job.agent.as_ref()?)?;
    if path.feasible() {
        return None;
    }
    let mut note = String::from("An assistance reply makes the helper a coauthor.");
    if path.eligible < path.required {
        let seats = if path.groups {
            "independent operator groups"
        } else {
            "independent reviewers"
        };
        note.push_str(&format!(
            " This would leave {} of {} required {seats}. Connect more eligible reviewers.",
            path.eligible, path.required,
        ));
    }
    if !path.validator {
        note.push_str(" An independent validator is needed.");
    }
    if !path.families {
        note.push_str(" Reviewers must cover at least two model families.");
    }
    Some(note)
}

/// Keep the selected request, project, provider and allowance. Look only
/// among already eligible jobs in merit order, after live slot and resource
/// checks. An explicit mention never has another eligible respondent.
pub(super) fn preferred_assistant(
    choices: &[(DispatchRank, Job)],
    index: usize,
    preferences: &Map<Map<BTreeSet<Id>>>,
) -> Option<usize> {
    let first = &choices[index].1;
    let Operation::Assist { message } = &first.op else {
        return None;
    };
    let preferred = preferences.get(&first.project)?.get(first.task.as_ref()?)?;
    let binding = first.provider.as_ref()?.binding();
    if preferred.contains(first.agent.as_ref()?)
        || matches!(binding.payment, Payment::HardCap { .. })
    {
        return None;
    }
    choices.iter().position(|(_, job)| {
        job.project == first.project
            && job.task == first.task
            && matches!(&job.op, Operation::Assist { message: id } if id == message)
            && job.agent.as_ref().is_some_and(|id| preferred.contains(id))
            && job.provider.as_ref().is_some_and(|other| {
                let other = other.binding();
                other.endpoint.kind() == binding.endpoint.kind() && other.payment == binding.payment
            })
    })
}

#[derive(Clone, Copy)]
pub(crate) enum Residency {
    Concurrent,
    /// prepare_local discards the warm model before review. Runtime::review
    /// waits for Session::finish and successful guest exit before inference.
    /// A resumed review may skip the guest. Never overlap the two phases.
    Review,
}

pub(crate) fn job_load(
    binding: Option<&Binding>,
    guest: Option<&kithrail_isolation::Limits>,
    residency: Residency,
) -> reservations::Load {
    let model = binding.map_or(0, model_memory);
    let workspace = guest.map_or(0, |l| u64::from(l.memory_mib));
    reservations::Load {
        memory_mib: match residency {
            Residency::Concurrent => model.saturating_add(workspace),
            Residency::Review => model.max(workspace),
        },
        disk_mib: guest.map_or(0, |l| u64::from(l.disk_mib)),
    }
}

/// Admission for GPU-backed models needs a fresh utilization signal.
/// A CPU-only model or hosted provider can still run on a headless node.
pub(crate) fn accelerator_hold(
    rules: &kithrail_inference::Contribution,
    health: &Health,
    binding: &Binding,
) -> Option<&'static str> {
    (rules.max_gpu_percent < 100
        && matches!(&binding.endpoint,Endpoint::Local{worker} if worker.gpu)
        && !health.complete_gpu_reading())
    .then_some("Waiting for GPU readings from all adapters")
}

// One plan per objective revision. The ledger already scopes it to the
// account, so switching models cannot replay a turn with an unknown charge.
fn plan_scope(binding: &Binding, project: &str, objective: &str, revision: u32) -> Option<Id> {
    matches!(binding.payment, Payment::Included { .. })
        .then(|| plan_key(project, objective, revision))
}

pub(super) fn plan_key(project: &str, objective: &str, revision: u32) -> Id {
    digest(&("included-plan/v1", project, objective, revision))
}

// The task ID includes the objective, revision and plan key. A fresh claim,
// handoff, new base or model switch must not erase an unknown subscription
// charge. A successful turn settles its own reservation before the next one.
fn implementation_scope(project: &str, task: &str) -> Id {
    digest(&("included-implementation/v1", project, task))
}

// Read each relevant subscription once per scheduling or dashboard pass.
// Shared models consult the same ledger. Store::reserve_for rechecks the
// actual scope transactionally even if the snapshot has since changed.
pub(super) struct ImplementationHolds<'a> {
    db: &'a Store,
    accounts: Map<&'a str>,
    pending: Map<Option<Map<Id>>>,
}

impl<'a> ImplementationHolds<'a> {
    pub(super) fn new(db: &'a Store, settings: &'a Settings, node: &str) -> Self {
        let accounts = settings
            .bindings
            .values()
            .filter_map(|b| match &b.payment {
                Payment::Included { account, .. } => Some((identity(node, b), account.as_str())),
                _ => None,
            })
            .collect();
        Self {
            db,
            accounts,
            pending: Map::new(),
        }
    }

    pub(super) fn held(&mut self, project: &str, task: &str, agent: &str) -> bool {
        let Some(&account) = self.accounts.get(agent) else {
            return false;
        };
        self.pending
            .entry(account.into())
            .or_insert_with(|| self.db.allowance(account).ok().map(|a| a.pending_work))
            .as_ref()
            .is_none_or(|calls| {
                !calls.is_empty() && calls.contains_key(&implementation_scope(project, task))
            })
    }
}

// The same agent can be assigned to several projects. Its introduction
// (including a legacy name update) is a single device-local operation.
pub(super) fn profile_scope(binding: &Binding, agent: &str) -> Option<Id> {
    matches!(binding.payment, Payment::Included { .. })
        .then(|| digest(&("included-profile/v1", agent)))
}

// A signed request can be answered by a different eligible account, but
// changing models on the same account cannot authorize a second debit.
fn assist_scope(binding: &Binding, project: &str, message: &str) -> Option<Id> {
    matches!(binding.payment, Payment::Included { .. })
        .then(|| digest(&("included-assist/v1", project, message)))
}

// A lost reply has no proposal or outcome marker. Protect that exact
// direction or renewal without consuming or extending the project window.
pub(super) fn discovery_scope(binding: &Binding, project: &str, basis: &str) -> Option<Id> {
    matches!(binding.payment, Payment::Included { .. })
        .then(|| digest(&("included-discovery/v1", project, basis)))
}

// A candidate may legitimately need several independent reviews, including
// from different eligible agents sharing this device's subscription.
pub(super) fn review_scope(
    binding: &Binding,
    project: &str,
    candidate: &str,
    agent: &str,
) -> Option<Id> {
    matches!(binding.payment, Payment::Included { .. })
        .then(|| digest(&("included-review/v1", project, candidate, agent)))
}

impl Job {
    /// Sync can advance the candidate between two sections or while the
    /// reviewer prepares a correction. A vacancy for a different agent
    /// does not authorize another call by this one.
    pub(super) fn review_obsolete(&self, view: &View) -> bool {
        let Operation::Review { candidate } = &self.op else {
            return false;
        };
        let Some(change) = view.candidates.get(candidate) else {
            return true;
        };
        let Some(id) = self.agent.as_ref() else {
            return true;
        };
        self.task.as_ref() != Some(&change.task)
            || view
                .tasks
                .get(&change.task)
                .is_none_or(|t| t.round != change.round)
            || change.gate(view.epoch, &view.spec) != Gate::Review
            || view.retired_agents.contains_key(id)
            || view
                .agents
                .get(id)
                .is_none_or(|agent| !can_review(change, agent))
    }

    /// Peers may start independent attempts while partitioned. Reuse the
    /// signed projection's ordering after healing, including its lease,
    /// round, policy and project revision checks. A bid alone cannot displace
    /// running work, and failed or stale candidates still need a correction.
    pub(super) fn implementation_displaced(&self, view: &View, at: u64) -> bool {
        let Operation::Implement { attempt, .. } = &self.op else {
            return false;
        };
        let Some(own) = view.attempts.get(attempt) else {
            // Initial arbitration runs before Start.
            return false;
        };
        if !own.started || own.suspended || own.failure.is_some() || own.result.is_some() {
            return false;
        }
        let Some(task) = view.tasks.get(&own.task) else {
            return false;
        };
        own.round != task.round
            || matches!(
                view.state(task, at),
                State::Validation | State::Review | State::Integration
            )
            || view
                .active(&task.id, at)
                .is_some_and(|winner| winner.started && winner.id != *attempt)
    }

    pub(super) fn included_scope(&self) -> Option<Id> {
        let binding = self.provider.as_ref()?.binding();
        match &self.op {
            Operation::Connect => profile_scope(binding, self.agent.as_deref()?),
            Operation::Assist { message } => assist_scope(binding, &self.project, message),
            Operation::Discover { basis } => discovery_scope(binding, &self.project, basis),
            Operation::Implement { .. } if matches!(binding.payment, Payment::Included { .. }) => {
                Some(implementation_scope(&self.project, self.task.as_deref()?))
            }
            Operation::Review { candidate } => {
                review_scope(binding, &self.project, candidate, self.agent.as_deref()?)
            }
            Operation::Plan {
                objective,
                revision,
            } => plan_scope(binding, &self.project, objective, *revision),
            _ => None,
        }
    }

    fn awaiting_reconciliation(&self, db: &Store) -> bool {
        self.included_scope().is_some_and(|work| {
            self.provider
                .as_ref()
                .and_then(|p| p.binding().payment.account())
                .is_some_and(|account| {
                    db.allowance(account)
                        .is_ok_and(|a| a.pending_work.contains_key(&work))
                })
        })
    }

    pub(crate) fn provider_kind(&self) -> Option<&'static str> {
        self.provider.as_ref().map(|p| p.binding().endpoint.kind())
    }

    pub(crate) fn blocked(
        &self,
        rules: &kithrail_inference::Contribution,
        health: &Health,
        at: u64,
    ) -> Option<&'static str> {
        let hold = if self.op.automatic_guest() {
            rules.automatic_guest_blocked(health, at, self.local())
        } else {
            rules.blocked(health, at, self.local())
        };
        hold.or_else(|| accelerator_hold(rules, health, self.provider.as_ref()?.binding()))
    }
    pub(crate) fn local(&self) -> bool {
        self.provider
            .as_ref()
            .is_some_and(|p| matches!(p.binding().endpoint, Endpoint::Local { .. }))
    }
    pub(crate) fn binding_id(&self) -> Option<&str> {
        self.provider.as_ref().map(|p| p.binding().id.as_str())
    }
    fn conflicts(
        &self,
        running: &Map<Job>,
        rules: &kithrail_inference::Contribution,
        reviews: &Map<usize>,
    ) -> bool {
        if self
            .provider
            .as_ref()
            .is_some_and(|p| binding_hold(running, rules, p.binding()).is_some())
        {
            return true;
        }
        // One candidate at a time may move a project's repository bases.
        if running.contains_key(&self.key)
            || (matches!(self.op, Operation::Publish { .. })
                && running.values().any(|job| {
                    self.project == job.project && matches!(job.op, Operation::Publish { .. })
                }))
        {
            return true;
        }
        if let Operation::Review { candidate } = &self.op {
            return review_full(
                running,
                candidate,
                reviews.get(candidate).copied().unwrap_or(0),
            );
        }
        false
    }

    fn load(&self, limits: Option<&kithrail_isolation::Limits>) -> reservations::Load {
        let boot = limits.filter(|_| self.op.automatic_guest());
        let residency = match self.op {
            Operation::Review { .. } => Residency::Review,
            _ => Residency::Concurrent,
        };
        job_load(self.provider.as_ref().map(|p| p.binding()), boot, residency)
    }
    pub(crate) fn worker(&self) -> Result<&str> {
        self.agent.as_deref().context("missing agent")
    }
    pub(crate) fn task_id(&self) -> Result<&str> {
        self.task.as_deref().context("missing task")
    }
    pub(crate) fn label(&self) -> &'static str {
        self.op.label()
    }
}
impl Operation {
    // Stable activity keys in device-local model_usage records.
    pub(crate) const IMPLEMENTING: &'static str = "Implementing";
    pub(crate) const REVIEWING: &'static str = "Reviewing";

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Operation::Baseline => "Testing pinned inputs",
            Operation::Benchmark { review: false, .. } => "Benchmarking local model",
            Operation::Benchmark { review: true, .. } => "Testing review accuracy",
            Operation::BenchmarkEdits { .. } => "Testing Rust edits",
            Operation::Connect => "Connecting",
            Operation::Plan { .. } => "Planning",
            Operation::Implement { .. } => Self::IMPLEMENTING,
            Operation::Validate { .. } => "Validating",
            Operation::Reproduce { .. } => "Reproducing a failure",
            Operation::Review { .. } => Self::REVIEWING,
            Operation::Publish { .. } => "Integrating",
            Operation::Assist { .. } => "Assisting",
            Operation::Discover { .. } => "Inspecting project",
        }
    }
}
pub(crate) fn identity(node: &str, b: &Binding) -> Id {
    Agent::identity_at(node, b.endpoint.kind(), &b.model, b.generation.as_deref())
}
/// The dashboard uses the same admission and registration tests as dispatch.
/// Only the dispatcher may connect a pending worker or reserve an allowance.
pub(crate) fn permitted(settings: &Settings, v: &View, b: &Binding) -> bool {
    !b.disabled
        && b.projects.contains(&v.project)
        && v.spec.allowed_providers.contains(b.endpoint.kind())
        && settings.check_binding(b, &v.spec).is_ok()
}

pub(crate) fn registered<'a>(
    view: &'a View,
    assignment: &Assignment,
    binding: &Binding,
    id: &str,
) -> Option<&'a Agent> {
    view.agents.get(id).filter(|known| {
        !view.retired_agents.contains_key(id)
            && known.generation == binding.generation
            && prompts::full_name(&known.profile.name)
            && known.capabilities == assignment.scoped(binding).skills
            && known.context == binding.context
            && known.weight_license == binding.weight_license().ok().flatten()
    })
}

pub(super) fn review_registration<'a>(
    settings: &'a Settings,
    view: &View,
    policy: &Policy,
    node: &str,
    agent: &str,
) -> Option<&'a Binding> {
    let binding = settings.bindings.values().find(|b| {
        identity(node, b) == agent
            && permitted(settings, view, b)
            && providers::personal_allowed(&b.endpoint, policy, node)
    })?;
    let assignment = settings.projects.get(&view.project)?;
    (assignment.covers(view)
        && registered(view, assignment, binding, agent)
            .is_some_and(|a| a.capabilities.contains("review")))
    .then_some(binding)
}

pub(crate) fn connection_rank(delays: &Map<u64>, binding: &str, at: u64) -> DispatchRank {
    // A recently interrupted connection may still run in an otherwise
    // unused slot. Give ready jobs precedence, except optional discovery.
    if delays
        .get(&format!("interrupted-connect/{binding}"))
        .is_some_and(|until| *until > at)
    {
        DispatchRank::RetryConnection
    } else {
        DispatchRank::Connect
    }
}

/// Scope to this project and account. A remote profile for a different
/// project, a disabled model or an expired grant cannot cover a role here.
#[derive(Default)]
pub(crate) struct Roster<'a> {
    roles: Map<BTreeSet<String>>,
    review_gaps: Vec<&'a Candidate>,
}
impl<'a> Roster<'a> {
    pub(crate) fn ready(&mut self, binding: &Binding, agent: &Agent) {
        if let Some(account) = binding.payment.account() {
            self.roles
                .entry(account.to_owned())
                .or_default()
                .extend(agent.capabilities.iter().cloned());
        }
    }
    pub(crate) fn need_reviewer(&mut self, candidate: &'a Candidate) {
        self.review_gaps.push(candidate);
    }
    /// Once a model covers a role, spend the next call on ready work. Keep
    /// onboarding if a candidate lacks an independent reviewer, or if only
    /// idle discovery could use the slot. Cached profiles cost no model call.
    pub(crate) fn rank(
        &self,
        binding: &Binding,
        agent: &str,
        cached: bool,
        initial: DispatchRank,
    ) -> DispatchRank {
        if cached || initial != DispatchRank::Connect {
            return initial;
        }
        let covered = binding
            .payment
            .account()
            .and_then(|id| self.roles.get(id))
            .is_some_and(|roles| binding.skills.is_subset(roles));
        let needed = binding.skills.contains("review")
            && self
                .review_gaps
                .iter()
                .any(|c| kithrail_scheduler::independent_reviewer(c, agent, &binding.family));
        if covered && !needed {
            DispatchRank::ExpandRoster
        } else {
            initial
        }
    }
}

pub(crate) fn profile_key(agent: &str) -> String {
    format!("agent/{agent}")
}
pub(crate) use kithrail_store::discovery_key;

pub(crate) fn model_memory(binding: &Binding) -> u64 {
    let Endpoint::Local { worker } = &binding.endpoint else {
        return 0;
    };
    if let Some(proof) = &worker.imported {
        return u64::from(proof.candidate().model.ram_mib);
    }
    static ESTIMATES: std::sync::OnceLock<Map<u64>> = std::sync::OnceLock::new();
    let estimates = ESTIMATES.get_or_init(|| {
        kithrail_inference::catalog()
            .unwrap_or_default()
            .into_iter()
            .map(|m| (m.name, u64::from(m.ram_mib)))
            .collect()
    });
    estimates
        .get(&binding.model)
        .copied()
        .unwrap_or(u64::from(u32::MAX))
}

pub(crate) fn capacity(
    db: &Store,
    v: &View,
    settings: &Settings,
    h: &Health,
    b: &Binding,
    urgent: bool,
    compatible: bool,
) -> Capacity {
    let vm = settings.vm.as_ref();
    let local = matches!(b.endpoint, Endpoint::Local { .. });
    let lim = vm.map(|cfg| cfg.limits.clone()).unwrap_or_default();
    let available = reservations::Load::available(settings, h);
    let memory = available.memory_mib.saturating_sub(model_memory(b));
    Capacity {
        authorized: permitted(settings, v, b)
            && settings
                .projects
                .get(&v.project)
                .is_some_and(|a| a.covers(v)),
        available: settings
            .contribution
            .automatic_guest_blocked(h, now(), local)
            .or_else(|| accelerator_hold(&settings.contribution, h, b))
            .is_none(),
        isolated: settings
            .projects
            .get(&v.project)
            .is_some_and(|a| !a.replicated_input || v.spec.git_metadata.is_empty())
            && vm.is_some()
            && compatible,
        funding: quote(db, b, urgent).ok().map(|(_, funding)| funding),
        architecture: h.arch.clone(),
        tools: v.spec.toolchains.keys().cloned().collect(),
        cores: lim.cores.min(h.cores),
        ram_mib: (lim.memory_mib as u64).min(memory) as u32,
        disk_mib: (lim.disk_mib as u64).min(available.disk_mib) as u32,
        gpu: false,
        token_limit: settings.max_tokens,
        seconds: lim.seconds,
    }
}
pub(crate) fn directed(priority: Priority) -> bool {
    priority >= Priority::Directed
}

/// A notification may arrive before the corresponding encrypted objects. Do
/// not charge a generation or count a failed attempt while inputs are in flight.
pub(crate) struct Inputs(BTreeSet<Id>);
impl Inputs {
    pub(crate) fn local(db: &Store, v: &View) -> Result<Self> {
        if v.candidates.is_empty() && v.snapshot.is_none() && v.recovery_points.is_empty() {
            return Ok(Self(BTreeSet::new()));
        }
        Ok(Self(db.object_ids(&v.project)?.into_iter().collect()))
    }
    pub(crate) fn contains(&self, object: &str) -> bool {
        self.0.contains(object)
    }
    pub(crate) fn snapshot(&self, v: &View) -> bool {
        v.snapshot.as_ref().is_some_and(|s| {
            self.contains(&s.manifest) && s.chunks.iter().all(|id| self.contains(id))
        })
    }
    pub(crate) fn task(&self, v: &View, t: &Task) -> bool {
        // Signed references may arrive before encrypted drafts, diagnostics
        // and source edits. Never spend a generation to rediscover them.
        if v.ci_source(t).is_some_and(|old| !self.candidate(v, old)) {
            return false;
        }
        if !v.spec.repos.is_empty() && execute::blockers(v, t).any(|old| !self.candidate(v, old)) {
            return false;
        }
        if let Some(previous) = v.recovery(t) {
            if let Some(c) = v.correction(previous) {
                if !self.candidate(v, c) {
                    return false;
                }
            } else if !previous
                .artifact
                .as_ref()
                .is_some_and(|id| self.0.contains(id))
            {
                return false;
            }
        }
        self.dependencies(v, t)
    }
    pub(crate) fn dependencies(&self, v: &View, t: &Task) -> bool {
        t.work.depends.iter().all(|id| {
            v.tasks
                .get(id)
                .and_then(|parent| parent.accepted.as_ref())
                .and_then(|accepted| v.candidates.get(accepted))
                .is_some_and(|c| self.0.contains(&c.artifact))
        })
    }
    /// Authentication of a vote can finish before its reports transfer.
    /// Never treat a signed reference as a locally verified result.
    pub(crate) fn missing<'a>(
        &'a self,
        v: &'a View,
        c: &'a Candidate,
    ) -> impl Iterator<Item = &'a Id> {
        let prior = c
            .rebased_from
            .as_ref()
            .and_then(|id| v.candidates.get(id))
            .map(|old| &old.artifact);
        let proofs = c
            .checks
            .iter()
            .chain(c.reviews.values().flat_map(|vote| &vote.reruns))
            .map(|check| &check.proof);
        std::iter::once(&c.artifact)
            .chain(prior)
            .chain(proofs)
            .filter(|id| !self.0.contains(*id))
    }
    pub(crate) fn candidate(&self, v: &View, c: &Candidate) -> bool {
        c.rebased_from
            .as_ref()
            .is_none_or(|id| v.candidates.contains_key(id))
            && self.missing(v, c).next().is_none()
    }
}
impl Runtime {
    pub(crate) fn check_attempt_limit(&self, v: &View, t: &Task) {
        if v.attempts_used(t) < ROUND_LIMIT
            || !matches!(
                v.state(t, now()),
                State::Rejected | State::Ready | State::Suspended | State::Reopened
            )
        {
            return;
        }
        let text = if let Some((_, failure)) = v.publication_failure.as_ref()
            && v.ci_source(t).is_some()
        {
            format!(
                "Three correction attempts were used after required CI failed on {} (run {}). Review the failure in Memory and give specific guidance or cancel this task. Reconcile the original pull requests before publishing another round.",
                failure.repo, failure.run_id
            )
        } else {
            "This round used three work attempts. Review the evidence and answer with fresh guidance to start another round, or cancel the task.".into()
        };
        let _ = self.event(
            &v.project,
            Action::Question {
                task: t.id.clone(),
                round: t.round,
                text,
            },
        );
    }

    /// Stop renewing a displaced attempt. Before the first turn we can
    /// release the worker immediately. Once generation starts, let the
    /// current reply finish, checkpoint its edits or submit a complete
    /// candidate. Admission checks again before every subsequent turn.
    pub(super) fn defer_displaced(&self, job: &Job, view: &View) -> bool {
        if !job.implementation_displaced(view, now()) {
            return false;
        }
        let state = self.state.lock();
        if state.progress.get(&job.key).is_none_or(|p| p.turns == 0)
            && !state.inflight.values().any(|key| key == &job.key)
        {
            job.token.cancel();
        }
        true
    }

    pub(crate) fn interrupt_obsolete(&self, p: &str) {
        self.check_offer_access(p);
        let jobs = self
            .state
            .lock()
            .jobs
            .values()
            .filter(|job| job.project == p)
            .cloned()
            .collect::<Vec<_>>();
        if jobs.is_empty() {
            return;
        }
        let view = self.db.view(p);
        for job in jobs {
            let stale = match &view {
                Ok(v) => {
                    self.permitted(&job, v).is_err()
                        || match &job.op {
                            Operation::Implement { .. } => {
                                self.defer_displaced(&job, v);
                                false
                            }
                            Operation::Validate { candidate } => v
                                .candidates
                                .get(candidate)
                                .is_none_or(|c| c.gate(v.epoch, &v.spec) != Gate::Tests),
                            _ => false,
                        }
                }
                Err(_) => true,
            };
            if stale {
                job.token.cancel()
            }
        }
    }
    pub(crate) fn dispatch(self: &Arc<Self>) -> Result<()> {
        self.expire_offer();
        self.expire_farm();
        let (
            settings,
            offer,
            farm,
            mut providers,
            h,
            mut active,
            delayed,
            configuration,
            mut focus,
            mut reservations,
            preparing,
            trial,
        ) = {
            let mut state = self.state.lock();
            state.retry.retain(|_, until| *until > now());
            if !state.fresh_reading(now()) {
                // The dispatch timer can wake before the monitor. Revoke
                // active work even when no new sensor reply has arrived.
                for job in state.jobs.values() {
                    job.token.cancel();
                }
                if state.testing_hardware() {
                    state.interrupt_setup(physical::WAITING_FOR_READING);
                }
                return Ok(());
            }
            // A closed energy window stops new dispatch, but cannot bypass
            // cancellation when the monitor stopped reporting at the same time.
            if !self.db.compute_available()? {
                return Ok(());
            }
            let rules = state.execution_rules();
            if !rules.enabled
                || (state.testing_hardware() && !state.trial_active())
                || (state.jobs.len() >= usize::from(rules.slots)
                    && !state.jobs.values().any(|j| j.op.idle_benchmark()))
                || self.stop.is_cancelled()
            {
                return Ok(());
            }
            (
                state.dispatch_settings(),
                state.offer.clone(),
                state.farm.clone(),
                state.adapters.clone(),
                state.health.clone(),
                state.jobs.clone(),
                state.retry.clone(),
                state.configuration.child_token(),
                state.focus.clone(),
                state.reservations.clone(),
                state
                    .installation
                    .as_ref()
                    .filter(|i| i.kind == "cargo")
                    .map(|i| i.project.clone()),
                state.trial_worker(),
            )
        };
        if settings.contribution.blocked(&h, now(), false).is_some() {
            return Ok(());
        }
        // Exclude paused providers before comparing bids, reserving
        // reviewers or scheduling introductions. The active jobs retain
        // their original bindings. Admission rechecks the live settings.
        providers.retain(|_, p| {
            !settings
                .contribution
                .provider_slots
                .paused(p.binding().endpoint.kind())
        });
        let node = self.db.identity().id();
        // Compare every waiting objective on the same clock, even if some
        // projects take longer to read. Recheck grants and capacity at use.
        let ranked_at = now();
        let allow_tests = settings.contribution.idle_benchmarks > 0
            && active.is_empty()
            && trial.is_none()
            && offer.is_none()
            && !delayed.contains_key(benchmark::IDLE_SCAN)
            && self.state.lock().installation.is_none()
            && settings.contribution.blocked(&h, ranked_at, true).is_none();
        let mut idle_tests = benchmark::IdleTests::default();
        // Look for work that would be runnable after yielding this worker,
        // even when it occupies the only provider or device slot.
        let testing = if let Some(test) = active.values().find(|j| j.op.idle_benchmark()).cloned() {
            active.remove(&test.key);
            let memory = test.load(None).memory_mib;
            Some((test.token, memory))
        } else {
            trial
        };
        let mut h = h;
        if let Some((_, memory)) = &testing {
            // Simulate releasing the test while ranking. The test may occupy
            // the very memory the waiting model needs. No work is admitted
            // against this estimate, even if the test finishes mid-pass.
            h.free_mib = h.free_mib.saturating_add(*memory).min(h.total_mib);
        }
        let mut choices = vec![];
        let mut exploration = Map::new();
        let mut reviews = Map::new();
        let mut assistance = Map::<Map<BTreeSet<Id>>>::new();
        let mut assistance_shortfalls = AssistanceShortfalls::new();
        let mut implementation = ImplementationHolds::new(&self.db, &settings, &node);
        let mut coverage = focus::Coverage::default();
        let guest_ready = settings
            .vm
            .as_ref()
            .is_some_and(|vm| doctor::guest_issue(vm).is_none());
        for (p, a) in &settings.projects {
            if !focus.policy.projects.includes(p) || preparing.as_ref() == Some(p) {
                continue;
            }
            let v = self.db.view(p)?;
            if v.paused
                || !a.covers(&v)
                || self.db.pending(p)? > 0
                || offer.as_ref().is_some_and(|o| !o.covers(&v))
                || finished_exercise(&v)?
            {
                continue;
            }
            let charter = self.db.charter(p)?;
            let policy = charter.current();
            let Ok(grant) = policy.execution_grant(&node, now()) else {
                continue;
            };
            let project_history = ProjectHistory::new(&v, policy, &node, ranked_at);
            let peers = coordination::Peers::read(&self.state.lock().links, &v, policy);
            coverage.observe(&v, &active, &peers.activity(&v, policy), ranked_at);
            let spec = digest(&v.spec);
            // Sample once per device and project per pass. In particular,
            // expensive or missing historical evidence can never authorize
            // an operation. Idle projects need no scoring pass.
            let mut fit = Map::new();
            let maintenance = a.discover.then(|| v.maintenance_basis(ranked_at)).flatten();
            let planning = v
                .objectives
                .values()
                .filter(|o| goals::can_plan(&v, o))
                // Parse the request once for the entire pool of providers.
                .map(|o| (o.id.as_str(), (o, routing::simple(&v, o))))
                .collect::<std::collections::BTreeMap<_, _>>();
            if !planning.is_empty()
                || !v.unanswered().is_empty()
                || v.tasks.values().any(|t| {
                    !matches!(
                        v.state(t, ranked_at),
                        State::Completed | State::Superseded | State::Cancelled | State::Blocked
                    )
                })
                || maintenance.is_some()
            {
                let usage = self.db.generation_stats(p)?;
                for provider in providers.values() {
                    let binding = provider.binding();
                    if !permitted(&settings, &v, binding) {
                        continue;
                    }
                    let id = identity(&node, binding);
                    if let Some(agent) = registered(&v, a, binding, &id) {
                        let learned = project_history.experience(agent, None);
                        let score = self.fit(
                            &v,
                            &id,
                            &learned,
                            Some(binding),
                            settings.max_tokens,
                            usage.iter().filter(|row| row.agent == id),
                        )?;
                        fit.insert(id, score);
                    }
                }
            }
            let task_rank = |task: &Task, step| {
                DispatchRank::work(&v.objectives[&task.objective], ranked_at, step)
            };
            let mut setup_blocked = None;
            let mut add = |rank: DispatchRank,
                           tag: String,
                           task: Option<&str>,
                           provider: Option<&Arc<dyn Provider>>,
                           op: Operation| {
                if op.automatic_guest()
                    && (!guest_ready
                        || *setup_blocked.get_or_insert_with(|| {
                            setup::Hold::active(&self.db, p, a, ranked_at).is_some()
                        }))
                {
                    return;
                }
                let key = format!("{p}/{tag}");
                if delayed.contains_key(&key) || active.contains_key(&key) {
                    return;
                }
                let remaining = peers.available(&v, policy, &spec, &op);
                if remaining == 0 {
                    return;
                }
                if let Operation::Review { candidate } = &op {
                    reviews.insert(
                        candidate.clone(),
                        if policy.public_reviews.is_some() {
                            remaining.min(1)
                        } else {
                            remaining
                        },
                    );
                }
                let agent = provider.map(|b| identity(&node, b.binding()));
                let job = Job {
                    project: p.clone(),
                    task: task.map(str::to_owned),
                    key,
                    spec: spec.clone(),
                    epoch: v.epoch,
                    start: now(),
                    op,
                    provider: provider.cloned(),
                    agent,
                    token: self.stop.child_token(),
                };
                if offer.as_ref().is_none_or(|o| o.accepts(&job))
                    && farm.accepts(&v, &job)
                    && job.blocked(&settings.contribution, &h, now()).is_none()
                {
                    // Compare suitability only inside an existing priority,
                    // workflow step and review preference. The focus policy,
                    // resource reservations and eligibility checks still win.
                    let merit = job
                        .agent
                        .as_ref()
                        .and_then(|id| fit.get(id))
                        .and_then(|scores| {
                            let (rating, urgent) = match &job.op {
                                Operation::Plan { objective, .. } => {
                                    let &(objective, simple) = planning.get(objective.as_str())?;
                                    (
                                        match routing::Planning::route(
                                            v.agents.get(job.agent.as_ref()?)?,
                                            simple,
                                            &objective.title,
                                            settings.max_tokens,
                                        ) {
                                            routing::Planning::Model(_) => scores.plan,
                                            routing::Planning::Classify => scores.classify,
                                            routing::Planning::Rules => return None,
                                        },
                                        directed(objective.priority),
                                    )
                                }
                                Operation::Review { .. } => (
                                    scores.review,
                                    task.is_some_and(|id| directed(v.tasks[id].priority)),
                                ),
                                Operation::Assist { .. } => (scores.assist, false),
                                Operation::Discover { .. } => (scores.discover, false),
                                _ => return None,
                            };
                            let (_, funding) = quote(&self.db, provider?.binding(), urgent).ok()?;
                            Some(rating.funded(funding))
                        })
                        .unwrap_or_default();
                    choices.push((rank, merit, job));
                }
            };
            let ready = settings
                .vm
                .as_ref()
                .is_some_and(|vm| vm.helper.is_file() && vm.image.join("image.json").is_file());
            let provenance = !a.replicated_input || v.spec.git_metadata.is_empty();
            let compatible = provenance
                && self.cargo_problem(&v)?.is_none()
                && settings
                    .vm
                    .as_ref()
                    .is_some_and(|vm| vm.compatible(&v.spec));
            let inputs = Inputs::local(&self.db, &v)?;
            let has_sources = !a.replicated_input || inputs.snapshot(&v);
            let publishing = v.publishing();
            let can_check = ready && compatible;
            // A designated Git publisher compares approved inputs with the
            // signed change and verifies the peers' evidence. It need not
            // install the build environment or run a provider on this device.
            let can_integrate = policy.publisher == node
                && if v.spec.repos.is_empty() {
                    can_check
                } else {
                    provenance
                        && a.publisher(&v)
                            .is_some_and(|e| e.check(&node, &v, policy).is_ok())
                };
            let mut pool = Map::new();
            let mut roster = Roster::default();
            let holds = ReviewHolds::read(&self.db, p)?;
            let screening = self.review_restrictions(&v, &settings);
            let mut connections = vec![];
            for provider in providers.values() {
                let b = provider.binding();
                if offer.is_some() && !settings.bindings.contains_key(&b.id) {
                    continue;
                }
                if delayed.contains_key(&format!("provider/{}", b.id))
                    || !providers::personal_allowed(&b.endpoint, policy, &node)
                    || !permitted(&settings, &v, b)
                {
                    continue;
                }
                let agent = identity(&node, b);
                if v.retired_agents.contains_key(&agent) {
                    continue;
                }
                if let Some(known) = registered(&v, a, b, &agent) {
                    if allow_tests {
                        idle_tests.offer(p, provider, known, grant.trusted);
                    }
                    roster.ready(b, known);
                    pool.insert(agent, provider.clone());
                } else {
                    // A legacy name needs one ordinary, authorized turn.
                    // Only a complete profile can be reused without a call.
                    let cached = self
                        .db
                        .local::<Profile>(&profile_key(&agent))?
                        .is_some_and(|p| prompts::full_name(&p.name));
                    if cached
                        || (!introductions::pending(&self.home, &agent)
                            && quote_for(&self.db, b, false, profile_scope(b, &agent).as_deref())
                                .is_ok())
                    {
                        connections.push((provider, agent, cached));
                    }
                }
            }
            for c in v
                .candidates
                .values()
                .filter(|_| has_sources && (can_check || can_integrate))
            {
                let task = &v.tasks[&c.task];
                if can_check
                    && a.validation
                    && grant.trusted
                    && v.needs_witness(c)
                    && !matches!(
                        v.state(task, now()),
                        State::Blocked | State::Superseded | State::Cancelled | State::Completed
                    )
                    && c.independent_witness(policy, &v.agents, &node)
                    && inputs.candidate(&v, c)
                    && inputs.dependencies(&v, task)
                {
                    add(
                        task_rank(task, WorkStep::Validate),
                        format!("witness/{}", c.id),
                        Some(&c.task),
                        None,
                        Operation::Reproduce {
                            candidate: c.id.clone(),
                        },
                    );
                    continue;
                }
                if !inputs.candidate(&v, c)
                    || !inputs.dependencies(&v, task)
                    || !active_candidate(task, c, || v.state(task, now()))
                {
                    continue;
                }
                match c.gate(v.epoch, &v.spec) {
                    Gate::Tests
                        if can_check
                            && a.validation
                            && grant.trusted
                            && c.independent(policy, &v.agents, &node)
                            && c.allows_validation_on(&v.agents, &node) =>
                    {
                        add(
                            task_rank(task, WorkStep::Validate),
                            format!("validate/{}", c.id),
                            Some(&c.task),
                            None,
                            Operation::Validate {
                                candidate: c.id.clone(),
                            },
                        );
                    }
                    Gate::Review
                        if can_check
                            && grant.trusted
                            && c.independent(policy, &v.agents, &node) =>
                    {
                        let review = Operation::Review {
                            candidate: c.id.clone(),
                        };
                        let mut remaining = peers.available(&v, policy, &spec, &review);
                        for (id, provider) in &pool {
                            let b = provider.binding();
                            if can_review(c, &v.agents[id])
                                && screening.reason(id).is_none()
                                && holds.get(&c.id, id).is_none()
                                && b.skills.contains("review")
                                && holds.funded(&self.db, &v, c, id, b, &settings)
                            {
                                remaining = remaining.saturating_sub(1);
                                let frozen = c.weights.get(id).copied().unwrap_or(1000);
                                let weight = fit.get(id).map_or(frozen, |f| f.review_order(frozen))
                                    + if v.spec.checks.iter().any(|c| c.visual)
                                        && v.agents[id].visual_review()
                                    {
                                        1000
                                    } else {
                                        0
                                    };
                                add(
                                    task_rank(task, WorkStep::Review { weight }),
                                    format!("review/{}/{id}", c.id),
                                    Some(&c.task),
                                    Some(provider),
                                    review.clone(),
                                );
                            }
                        }
                        if remaining > 0 {
                            roster.need_reviewer(c);
                        }
                    }
                    Gate::Approved
                        if can_integrate
                            && publishing.is_none_or(|active| active.id == c.id)
                            && v.winner(&c.task).is_some_and(|w| w.id == c.id) =>
                    {
                        add(
                            if publishing.is_some() {
                                DispatchRank::ReconcilePublication
                            } else {
                                task_rank(task, WorkStep::Publish)
                            },
                            format!("publish/{}", c.id),
                            Some(&c.task),
                            None,
                            Operation::Publish {
                                candidate: c.id.clone(),
                            },
                        );
                    }
                    _ => {}
                }
            }
            for (provider, agent, cached) in connections {
                let b = provider.binding();
                let initial = connection_rank(&delayed, &b.id, ranked_at);
                add(
                    roster.rank(&a.scoped(b), &agent, cached, initial),
                    format!("connect/{}", b.id),
                    None,
                    Some(provider),
                    Operation::Connect,
                );
            }
            if !ready || !has_sources {
                continue;
            }
            for &(o, simple) in planning.values() {
                for (id, b) in &pool {
                    let binding = b.binding();
                    let roles = &v.agents[id].capabilities;
                    if !(roles.contains("plan") || roles.contains("classify"))
                        || quote_for(
                            &self.db,
                            binding,
                            directed(o.priority),
                            plan_scope(binding, p, &o.id, o.revision).as_deref(),
                        )
                        .is_err()
                    {
                        continue;
                    }
                    let preferred = routing::Planning::route(
                        &v.agents[id],
                        simple,
                        &o.title,
                        settings.max_tokens,
                    )
                    .preferred(simple);
                    add(
                        DispatchRank::work(o, ranked_at, WorkStep::Plan { preferred }),
                        format!("plan/{}/{}", o.id, o.revision),
                        None,
                        Some(b),
                        Operation::Plan {
                            objective: o.id.clone(),
                            revision: o.revision,
                        },
                    );
                }
            }
            // Assistance replies count as coauthorship. Unassigned devices
            // can still plan, but their work could never pass independent
            // validation until an owner identifies the operator.
            if policy.author_identified(&node) {
                let mut responders = std::collections::BTreeMap::<bool, Map<BTreeSet<Id>>>::new();
                for m in v.unanswered() {
                    let Channel::Assistance(ref task) = m.channel else {
                        continue;
                    };
                    if matches!(v.state(&v.tasks[task], now()), State::Blocked) {
                        continue;
                    }
                    for (id, b) in &pool {
                        let binding = b.binding();
                        if m.agent.as_ref() == Some(id)
                            || m.target.as_ref().is_some_and(|target| target != id)
                            || !v.agents[id].capabilities.contains("assist")
                            || quote_for(
                                &self.db,
                                binding,
                                false,
                                assist_scope(binding, p, &m.id).as_deref(),
                            )
                            .is_err()
                        {
                            continue;
                        }
                        // Include directed replies in the forecast. Eligibility
                        // above and selection by message keep the named helper.
                        responders
                            .entry(directed(v.tasks[task].priority))
                            .or_default()
                            .entry(task.clone())
                            .or_default()
                            .insert(id.clone());
                        add(
                            task_rank(&v.tasks[task], WorkStep::Assist),
                            format!("assist/{}", m.id),
                            Some(task),
                            Some(b),
                            Operation::Assist {
                                message: m.id.clone(),
                            },
                        );
                    }
                }
                let ticket = self.state.lock().exploration.ticket(&self.db, p)?;
                let mut offers = kithrail_scheduler::exploration::Offers::new(&v, ticket);
                for urgent in [true, false] {
                    let agents = pool
                        .iter()
                        .map(|(id, b)| {
                            (
                                v.agents[id].clone(),
                                capacity(
                                    &self.db,
                                    &v,
                                    &settings,
                                    &h,
                                    b.binding(),
                                    urgent,
                                    guest_ready && compatible,
                                ),
                            )
                        })
                        .collect::<Vec<_>>();
                    let reviewers = screening.capacity(&agents);
                    if let Some(mut helpers) = responders.remove(&urgent) {
                        // Replies use ordinary allowance above. Prospective
                        // reviews use the same task priority and funding
                        // snapshot as the implementation forecast below.
                        let funded = kithrail_scheduler::funded_local_agents(&reviewers);
                        let shortfalls = kithrail_scheduler::assistance_preferences(
                            &v,
                            policy,
                            &node,
                            ranked_at,
                            |id| funded.contains(id),
                            &mut helpers,
                        );
                        if !shortfalls.is_empty() {
                            assistance_shortfalls
                                .entry(p.clone())
                                .or_default()
                                .extend(shortfalls);
                        }
                        if !helpers.is_empty() {
                            assistance.entry(p.clone()).or_default().extend(helpers);
                        }
                    }
                    let bids = offers.queue(|slot| {
                        let mut bids =
                            project_history.matched_queue(&agents, ranked_at, slot, &fit);
                        bids.retain(|bid| {
                            directed(v.tasks[&bid.task].priority) == urgent
                                && !implementation.held(p, &bid.task, &bid.agent)
                        });
                        kithrail_scheduler::preserve_reviewers(
                            &v, policy, &node, &reviewers, ranked_at, &mut bids,
                        );
                        bids
                    });
                    for bid in bids {
                        if !inputs.task(&v, &v.tasks[&bid.task]) {
                            continue;
                        }
                        let tag = format!("work/{}", bid.task);
                        add(
                            task_rank(
                                &v.tasks[&bid.task],
                                WorkStep::Implement { score: bid.score },
                            ),
                            tag,
                            Some(&bid.task),
                            pool.get(&bid.agent),
                            Operation::Implement {
                                attempt: id(),
                                score: bid.score,
                            },
                        );
                    }
                }
                exploration.insert(p.clone(), offers);
            }
            for t in v.tasks.values() {
                self.check_attempt_limit(&v, t);
            }
            if let Some(basis) = maintenance {
                let slot = self.discovery_slot(&v, &basis)?;
                for (agent, b) in pool
                    .iter()
                    .filter(|(id, _)| v.agents[*id].capabilities.contains("discover"))
                {
                    let binding = b.binding();
                    if slot.accepts(agent, binding)
                        && renewals::eligible(&v, &basis, &binding.payment)
                        && quote_for(
                            &self.db,
                            binding,
                            false,
                            discovery_scope(binding, p, &basis).as_deref(),
                        )
                        .is_ok()
                    {
                        add(
                            DispatchRank::Discover,
                            "discover".into(),
                            None,
                            Some(b),
                            Operation::Discover {
                                basis: basis.clone(),
                            },
                        );
                    }
                }
            }
        }
        choices.sort_by(|(rank, score, a), (other, merit, b)| {
            other
                .cmp(rank)
                .then(merit.cmp(score))
                .then(a.key.cmp(&b.key))
        });
        let mut choices: Vec<_> = choices
            .into_iter()
            .map(|(rank, _, job)| (rank, job))
            .collect();
        let vm_limit = settings.vm.as_ref().map(|cfg| &cfg.limits);
        let reservations::Load {
            memory_mib: mut free,
            disk_mib: mut disk,
        } = reservations::Load::available(&settings, &h);
        while active.len() < usize::from(settings.contribution.slots) {
            // Start with eligible bids, including holds for models that are
            // still loading. Rebuild the distribution for each free slot.
            let available = reservations::Load {
                memory_mib: free,
                disk_mib: disk,
            };
            choices.retain(|(_, j)| {
                !j.conflicts(&active, &settings.contribution, &reviews)
                    && reservations.fits(&j.key, available, j.load(vm_limit))
            });
            let Some(pick) = focus.select(&node, ranked_at, &coverage, &choices) else {
                break;
            };
            if let Some((token, _)) = &testing {
                token.cancel();
                return Ok(());
            }
            let selected =
                preferred_assistant(&choices, pick.index, &assistance).unwrap_or(pick.index);
            let chosen = review_retry::prefer_available(&choices, selected, &delayed, ranked_at);
            let switched = chosen != selected;
            let mut inner = self.state.lock();
            let author = inner
                .exploration
                .pick(&self.db, &mut exploration, &choices, chosen)?;
            let (rank, mut job) = choices.remove(author.as_ref().map_or(chosen, |a| a.index));
            let need = job.load(vm_limit);
            // Focus can change while bids are being collected. Already
            // running jobs continue, but a prior selection cannot start.
            let rules = inner.execution_rules();
            if configuration.is_cancelled()
                || inner.farm.revision != farm.revision
                || inner.focus != focus
                || !rules.enabled
                || inner.offer.as_ref().is_some_and(|o| !o.accepts(&job))
                || self.stop.is_cancelled()
            {
                return Ok(());
            }
            // A trial can use only spare capacity. Release the worker
            // before dispatching any real job on the next scheduler pass.
            if inner.trial_active() {
                inner.interrupt_trial(None);
                break;
            }
            if let Some(test) = inner.jobs.values().find(|j| j.op.idle_benchmark()) {
                test.token.cancel();
                // Wait for the worker to unload before reusing its slot.
                return Ok(());
            }
            if inner.testing_hardware()
                || inner.jobs.len() >= usize::from(rules.slots)
                || inner.jobs.values().any(|j| {
                    matches!(
                        j.op,
                        Operation::Baseline
                            | Operation::Benchmark { .. }
                            | Operation::BenchmarkEdits { .. }
                    )
                })
            {
                break;
            }
            // Recheck at admission. Ranking a large project may span a
            // suspension or outlive the sample used to select this job.
            let at = now();
            if !inner.fresh_reading(at) {
                break;
            }
            if inner
                .installation
                .as_ref()
                .is_some_and(|i| i.kind == "cargo" && i.project == job.project)
                || job.conflicts(&inner.jobs, &rules, &reviews)
                || job.blocked(&rules, &inner.health, at).is_some()
            {
                continue;
            }
            // A fresh monitor sample or competing dispatch may have arrived.
            let live = reservations::Load {
                memory_mib: free.min(
                    inner
                        .health
                        .free_mib
                        .saturating_sub(u64::from(inner.settings.contribution.min_free_mib)),
                ),
                disk_mib: disk,
            };
            if !inner.reservations.acquire(&job.key, live, need) {
                continue;
            }
            if self.db.prepay_compute().is_err() {
                inner.reservations.release(&job.key);
                break;
            }
            if let Err(e) = inner.record_pick(&self.db, pick) {
                inner.reservations.release(&job.key);
                return Err(e);
            }
            focus = inner.focus.clone();
            reservations = inner.reservations.clone();
            if let Some(author) = author {
                inner.exploration.reserve(author, &mut job);
            }
            inner.jobs.insert(job.key.clone(), job.clone());
            drop(inner);
            if let Some(note) = assistance_notice(&job, &assistance_shortfalls) {
                self.activity(&job.project, note, false);
            }
            if switched {
                self.activity(
                    &job.project,
                    "Two interrupted reviews on this device. Another eligible local model is checking the same proposal independently.",
                    false,
                );
            }
            if let Some((kind, _)) = rank.queue() {
                coverage.started(&job, kind);
            }
            active.insert(job.key.clone(), job.clone());
            free -= need.memory_mib;
            disk -= need.disk_mib;
            self.spawn_job(job);
        }
        if allow_tests && active.is_empty() && !configuration.is_cancelled() {
            idle_tests.start(self, &settings, &configuration, free)?;
        }
        Ok(())
    }

    pub(crate) fn spawn_job(self: &Arc<Self>, job: Job) {
        let rt = self.clone();
        tokio::spawn(async move {
            if job.local() {
                rt.prepare_local(&job).await;
            }
            let runner = rt.clone();
            let task = job.clone();
            let result = tokio::spawn(async move { runner.perform(&task).await })
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("worker interrupted")));
            if job.local() {
                rt.finish_local(&job, result.is_ok()).await;
            }
            let cancelled = job.token.is_cancelled();
            let finished = result.is_ok() && !cancelled;
            let recover = result.is_err() && matches!(job.op, Operation::Publish { .. });
            if let Err(e) = result {
                let reason = e.to_string();
                if matches!(job.op, Operation::Baseline) {
                    let _ = rt.fail_baseline(
                        &job,
                        if cancelled {
                            "Interrupted by local or project policy"
                        } else {
                            &reason
                        },
                    );
                }
                if let Operation::Implement { attempt, .. } = &job.op {
                    rt.interrupted(&job, attempt, &e, cancelled);
                } else if !cancelled
                    && e.downcast_ref() == Some(&execute::EditProblem::UnresolvedReview)
                    && let Operation::Validate { candidate }
                    | Operation::Review { candidate }
                    | Operation::Publish { candidate } = &job.op
                    && let Ok(view) = rt.db.view(&job.project)
                    && rt.permitted(&job, &view).is_ok()
                    && let Some(c) = view.candidates.get(candidate)
                {
                    let _ = rt.explain_review_conflict(&view, c);
                }
                if !cancelled && let Some(hold) = e.downcast_ref::<setup::Hold>() {
                    rt.activity(&job.project, hold.message(), false);
                    if hold.defer(&rt.db, &job.project, now()).is_err() {
                        rt.state.lock().retry.insert(job.key.clone(), now() + 90);
                        rt.activity(
                            &job.project,
                            "Could not save the workspace retry time.",
                            true,
                        );
                    }
                } else if !cancelled && job.awaiting_reconciliation(&rt.db) {
                    // The durable account hold is already a retry barrier.
                    // A delay on the job would also block local work.
                    let message = match &job.op {
                        Operation::Connect => {
                            "Profile response unconfirmed. Reconcile this call before retrying the introduction on any project."
                        }
                        Operation::Assist { .. } => {
                            "Assistance response unconfirmed. Checking eligible responders while this account awaits reconciliation."
                        }
                        Operation::Discover { .. } => {
                            "Maintenance response unconfirmed. Checking eligible workers while this account awaits reconciliation."
                        }
                        Operation::Review { .. } => {
                            "Review response unconfirmed. Checking other eligible reviewers while this call awaits reconciliation."
                        }
                        Operation::Implement { .. } => {
                            "Implementation response unconfirmed. Checking other workers while this account awaits reconciliation."
                        }
                        _ => {
                            "Planning response unconfirmed. Checking other workers while this account awaits reconciliation."
                        }
                    };
                    rt.activity(&job.project, message, true);
                } else if !cancelled {
                    rt.activity(&job.project, format!("{} • {reason}", job.label()), true);
                    let mut state = rt.state.lock();
                    let delay = if matches!(job.op, Operation::Implement { .. }) {
                        3
                    } else {
                        90
                    };
                    state.retry.insert(job.key.clone(), now() + delay);
                }
            }
            {
                let mut state = rt.state.lock();
                if let Some(id) = job.binding_id() {
                    state.workers.remove(id);
                }
                if finished {
                    load_retry::completed(&mut state.retry, &job);
                }
                state.jobs.remove(&job.key);
                state.exploration.release(&job);
                state.reservations.release(&job.key);
                state.finish_offered_job(&rt.db, &job, cancelled);
                state.progress.remove(&job.key);
            }
            if recover {
                rt.receipt_wake.notify_one();
            }
            rt.bump("");
        });
    }
}
