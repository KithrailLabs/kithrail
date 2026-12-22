use super::*;
use kithrail_providers::{Binding, Payment};
use kithrail_scheduler::{Capacity, DispatchRank, WorkStep, can_review, experience, matched_queue};
use std::collections::BTreeSet;

pub(super) mod review_retry;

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

pub(crate) fn binding_hold(
    running: &Map<Job>,
    rules: &kithrail_inference::Contribution,
    binding: &Binding,
) -> Option<&'static str> {
    if running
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

pub(crate) fn review_full(running: &Map<Job>, candidate: &str, remaining: usize) -> bool {
    let limit = remaining.min(2);
    running
        .values()
        .filter(|j| matches!(&j.op, Operation::Review {candidate: id} if id == candidate))
        .take(limit)
        .count()
        >= limit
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

impl Job {
    pub(crate) fn provider_kind(&self) -> Option<&'static str> {
        self.provider.as_ref().map(|p| p.binding().endpoint.kind())
    }

    pub(crate) fn blocked(
        &self,
        rules: &kithrail_inference::Contribution,
        health: &Health,
        at: u64,
    ) -> Option<&'static str> {
        if self.op.automatic_guest() {
            rules.automatic_guest_blocked(health, at, self.local())
        } else {
            rules.blocked(health, at, self.local())
        }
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
    Agent::identity(node, b.endpoint.kind(), &b.model)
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
        prompts::full_name(&known.profile.name)
            && known.capabilities == assignment.scoped(binding).skills
            && known.context == binding.context
            && known.weight_license == binding.weight_license().ok().flatten()
    })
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
pub(crate) fn discovery_key(p: &str) -> String {
    format!("discovery/{p}")
}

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
                            Operation::Plan {
                                objective,
                                revision,
                            } => v
                                .objectives
                                .get(objective)
                                .is_none_or(|o| !v.needs_plan(o) || o.revision != *revision),
                            Operation::Review { candidate } => v
                                .candidates
                                .get(candidate)
                                .is_none_or(|c| c.gate(v.epoch, &v.spec) != Gate::Review),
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
        let (
            settings,
            offer,
            providers,
            h,
            mut active,
            delayed,
            configuration,
            mut focus,
            mut reservations,
            preparing,
        ) = {
            let mut state = self.state.lock();
            state.retry.retain(|_, until| *until > now());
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
            )
        };
        if settings.contribution.blocked(&h, now(), false).is_some() {
            return Ok(());
        }
        let node = self.db.identity().id();
        // Compare every waiting objective on the same clock, even if some
        // projects take longer to read. Recheck grants and capacity at use.
        let ranked_at = now();
        let allow_tests = settings.contribution.idle_benchmarks > 0
            && active.is_empty()
            && offer.is_none()
            && !delayed.contains_key(benchmark::IDLE_SCAN)
            && self.state.lock().installation.is_none()
            && settings.contribution.blocked(&h, ranked_at, true).is_none();
        let mut idle_tests = benchmark::IdleTests::default();
        // Look for work that would be runnable after yielding this worker,
        // even when it occupies the only provider or device slot.
        let testing = active.values().find(|j| j.op.idle_benchmark()).cloned();
        let mut h = h;
        if let Some(test) = &testing {
            active.remove(&test.key);
            // Simulate releasing the test while ranking. The test may occupy
            // the very memory the waiting model needs. No work is admitted
            // against this estimate, even if the test finishes mid-pass.
            h.free_mib = h
                .free_mib
                .saturating_add(test.load(None).memory_mib)
                .min(h.total_mib);
        }
        let mut choices = vec![];
        let mut reviews = Map::new();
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
            {
                continue;
            }
            let charter = self.db.charter(p)?;
            let policy = charter.current();
            let Ok(grant) = policy.execution_grant(&node, now()) else {
                continue;
            };
            coverage.observe(&v, &active, ranked_at);
            let peers = coordination::Peers::read(&self.state.lock().links, &v, policy);
            let spec = digest(&v.spec);
            // Sample once per device and project per pass. In particular,
            // expensive or missing historical evidence can never authorize
            // an operation. Idle projects need no scoring pass.
            let mut fit = Map::new();
            if v.objectives.values().any(|o| v.needs_plan(o))
                || !v.unanswered().is_empty()
                || v.tasks.values().any(|t| {
                    !matches!(
                        v.state(t, ranked_at),
                        State::Completed | State::Superseded | State::Cancelled | State::Blocked
                    )
                })
                || (a.discover && v.discovery_basis().is_some())
            {
                let usage = self.db.generation_stats(p)?;
                for provider in providers.values() {
                    let binding = provider.binding();
                    if !permitted(&settings, &v, binding) {
                        continue;
                    }
                    let id = identity(&node, binding);
                    if let Some(agent) = registered(&v, a, binding, &id) {
                        let learned = experience(&v, agent, None);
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
            let mut add = |rank: DispatchRank,
                           tag: String,
                           task: Option<&str>,
                           provider: Option<&Arc<dyn Provider>>,
                           op: Operation| {
                if !guest_ready && op.automatic_guest() {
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
                                    let objective = &v.objectives[objective];
                                    (
                                        if routing::classify_only(
                                            &v,
                                            objective,
                                            v.agents.get(job.agent.as_ref()?)?,
                                            job.local(),
                                        ) {
                                            scores.classify
                                        } else {
                                            scores.plan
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
            let compatible = (!a.replicated_input || v.spec.git_metadata.is_empty())
                && self.cargo_problem(&v)?.is_none()
                && settings
                    .vm
                    .as_ref()
                    .is_some_and(|vm| vm.compatible(&v.spec));
            let inputs = Inputs::local(&self.db, &v)?;
            let has_sources = !a.replicated_input || inputs.snapshot(&v);
            let publishing = v.publishing();
            let mut pool = Map::new();
            let mut roster = Roster::default();
            let holds = ReviewHolds::read(&self.db, p)?;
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
                            && exposure(&self.db, b, false).is_ok())
                    {
                        connections.push((provider, agent, cached));
                    }
                }
            }
            for c in v
                .candidates
                .values()
                .filter(|_| ready && has_sources && compatible)
            {
                let task = &v.tasks[&c.task];
                if a.validation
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
                if c.round != task.round
                    || !inputs.candidate(&v, c)
                    || !inputs.dependencies(&v, task)
                    || matches!(
                        v.state(task, now()),
                        State::Completed | State::Cancelled | State::Blocked | State::Superseded
                    )
                {
                    continue;
                }
                match c.gate(v.epoch, &v.spec) {
                    Gate::Tests
                        if a.validation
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
                    Gate::Review if grant.trusted && c.independent(policy, &v.agents, &node) => {
                        let review = Operation::Review {
                            candidate: c.id.clone(),
                        };
                        let mut remaining = peers.available(&v, policy, &spec, &review);
                        for (id, provider) in &pool {
                            let b = provider.binding();
                            if can_review(c, &v.agents[id])
                                && holds.get(&c.id, id).is_none()
                                && b.skills.contains("review")
                                && exposure(&self.db, b, directed(task.priority)).is_ok()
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
                        if policy.publisher == node
                            && publishing.is_none_or(|active| active.id == c.id)
                            && (v.spec.repos.is_empty()
                                || a.publisher(&v)
                                    .is_some_and(|e| e.check(&node, &v, policy).is_ok()))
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
            for o in v
                .objectives
                .values()
                .filter(|o| v.needs_plan(o) && v.goal_problem(o).is_none())
            {
                let simple = routing::simple(&v, o);
                for (id, b) in &pool {
                    let binding = b.binding();
                    let roles = &v.agents[id].capabilities;
                    if !(roles.contains("plan") || roles.contains("classify"))
                        || exposure(&self.db, binding, directed(o.priority)).is_err()
                    {
                        continue;
                    }
                    let preferred = simple || roles.contains("plan");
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
                for m in v.unanswered() {
                    let Channel::Assistance(ref task) = m.channel else {
                        continue;
                    };
                    if matches!(v.state(&v.tasks[task], now()), State::Blocked) {
                        continue;
                    }
                    for (id, b) in &pool {
                        if m.agent.as_ref() == Some(id)
                            || m.target.as_ref().is_some_and(|target| target != id)
                            || !v.agents[id].capabilities.contains("assist")
                            || exposure(&self.db, b.binding(), false).is_err()
                        {
                            continue;
                        }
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
                    for bid in matched_queue(&v, &agents, ranked_at, v.attempts.len() as u64, &fit)
                    {
                        if directed(v.tasks[&bid.task].priority) != urgent
                            || !inputs.task(&v, &v.tasks[&bid.task])
                        {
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
            }
            for t in v.tasks.values() {
                if v.attempts_used(t) >= ROUND_LIMIT
                    && matches!(
                        v.state(t, now()),
                        State::Rejected | State::Ready | State::Suspended | State::Reopened
                    )
                {
                    let _=self.event(p,Action::Question{task:t.id.clone(),round:t.round,text:"This round used three work attempts. Review the evidence, then reopen with guidance or cancel.".into()});
                }
            }
            if a.discover
                && let Some(basis) = v.discovery_basis()
                && self.db.local::<Id>(&discovery_key(p))?.as_ref() != Some(&basis)
            {
                for (_, b) in pool
                    .iter()
                    .filter(|(id, _)| v.agents[*id].capabilities.contains("discover"))
                {
                    if exposure(&self.db, b.binding(), false).is_ok() {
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
            if let Some(test) = &testing {
                test.token.cancel();
                return Ok(());
            }
            let chosen = review_retry::prefer_available(&choices, pick.index, &delayed, ranked_at);
            let switched = chosen != pick.index;
            let (rank, job) = choices.remove(chosen);
            let need = job.load(vm_limit);
            let mut inner = self.state.lock();
            // Focus can change while bids are being collected. Already
            // running jobs continue, but a prior selection cannot start.
            let rules = inner.execution_rules();
            if configuration.is_cancelled()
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
            if inner
                .installation
                .as_ref()
                .is_some_and(|i| i.kind == "cargo" && i.project == job.project)
                || job.conflicts(&inner.jobs, &rules, &reviews)
                || job.blocked(&rules, &inner.health, now()).is_some()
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
            if let Err(e) = inner.record_pick(&self.db, pick) {
                inner.reservations.release(&job.key);
                return Err(e);
            }
            focus = inner.focus.clone();
            reservations = inner.reservations.clone();
            inner.jobs.insert(job.key.clone(), job.clone());
            drop(inner);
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
                if !cancelled {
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
                state.jobs.remove(&job.key);
                state.reservations.release(&job.key);
                state.finish_offered_job(&rt.db, &job, cancelled);
                state.progress.remove(&job.key);
            }
            rt.bump("");
        });
    }
}
