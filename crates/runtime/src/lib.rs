//! Persistent node runtime. Organization events are signed and replicated.
//! Local capacity, credentials, filesystem permissions and billing stay here.
use anyhow::{Context, Result, bail, ensure};
use kithrail_core::*;
use kithrail_inference::{Contribution, Health, Monitor};
use kithrail_providers::{Completion, Endpoint, Prompt, Provider, Update};
use kithrail_store::Store;
use kithrail_sync::Peer;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;

mod independence;
mod providers;
mod publishing;
pub use independence::ReviewGroups;
pub use providers::{ProviderSetup, Source};
mod doctor;
mod focus;
mod goals;
pub use goals::{GoalInput, MeasurementInput};
mod install;
mod introductions;
pub use introductions::introduce;
mod intake;
pub use intake::IntakeRequest;
mod licenses;
mod trials;
pub use trials::TrialPolicy;
mod ollama;
mod settings;
pub use doctor::{export_worker, inspect_installation};
mod dependencies;
pub use settings::*;
mod attestation;
mod baseline;
mod benchmark;
mod control;
mod coordination;
mod dashboard;
mod execute;
mod network;
mod outcomes;
mod preload;
mod prompts;
mod records;
mod releases;
pub use releases::check_release;
mod relocation;
mod reservations;
mod routing;
mod snapshot;
mod volunteer;
pub use volunteer::ComputeRequest;
mod review_holds;
mod source;
mod workflow;
pub use control::*;
pub use dashboard::*;
use review_holds::ReviewHolds;
use workflow::{Job, Operation};

#[derive(Serialize, Clone, Debug, Default)]
pub struct Link {
    pub endpoint: Id,
    pub project: Id,
    pub last_sync: u64,
    /// Local wall time when this uninterrupted stretch of pulls began.
    pub pulling_since: Option<u64>,
    pub last_pull_ms: Option<u64>,
    /// Pulls recovered after a stalled exchange or overlapping policy change.
    pub reconnects: u64,
    #[serde(skip)]
    active_pulls: usize,
    #[serde(skip)]
    offers: coordination::Offers,
    pub online: bool,
    pub received: u64,
    pub deferred: usize,
    pub deferred_bytes: u64,
    #[serde(default)]
    pub largest_deferred: u64,
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Activity {
    pub time: u64,
    pub project: Id,
    pub message: String,
    pub error: bool,
}

#[derive(Default, Serialize, Clone)]
struct Progress {
    /// Node-local phase only. Generated text never enters status or sync.
    phase: Option<&'static str>,
    step: Option<String>,
    turns: u32,
    response_bytes: u64,
    transfer: Option<kithrail_isolation::TransferMeter>,
    usage: Usage,
}
struct Inner {
    offer: Option<volunteer::Offer>,
    installation: Option<install::Installation>,
    progress: Map<Progress>,
    inflight: std::collections::BTreeSet<Id>,
    settings: Settings,
    adapters: Map<Arc<dyn Provider>>,
    health: Health,
    links: Map<Link>,
    jobs: Map<Job>,
    focus: focus::Focus,
    last_focus: Option<focus::Selection>,
    reservations: reservations::Reservations,
    retry: Map<u64>,
    feed: Vec<Activity>,
    workers: Map<(u32, u64)>,
    available: Map<bool>,
    configuration: CancellationToken,
}
impl Inner {
    fn defer_for_memory(&mut self, binding: &str, until: u64, connecting: bool) {
        let delay = self.retry.entry(format!("provider/{binding}")).or_default();
        *delay = (*delay).max(until);
        let after = delay.saturating_add(120);
        if connecting {
            // Even when a provider may be retried, leave ready work (e.g.
            // validation without a model) ahead of another expensive load.
            let rank = self
                .retry
                .entry(format!("interrupted-connect/{binding}"))
                .or_default();
            *rank = (*rank).max(after);
        }
    }
}

pub struct Runtime {
    #[cfg(test)]
    test_publisher: std::sync::OnceLock<tests::publication::Fixture>,
    pub db: Store,
    pub home: PathBuf,
    pub peer: Option<Arc<Peer>>,
    sources: source::Sources,
    sign_in: Mutex<Option<CancellationToken>>,
    intake_lock: tokio::sync::Mutex<()>,
    warm: tokio::sync::Mutex<Option<preload::Warm>>,
    state: Mutex<Inner>,
    wake: Notify,
    revision: AtomicU64,
    signals: broadcast::Sender<network::Change>,
    pub stop: CancellationToken,
}

struct ActiveCall<'a>(&'a Runtime, Id);
impl Drop for ActiveCall<'_> {
    fn drop(&mut self) {
        self.0.state.lock().inflight.remove(&self.1);
    }
}

impl Runtime {
    pub fn new(db: Store, home: PathBuf, peer: Option<Peer>) -> Result<Arc<Self>> {
        let mut settings: Settings = db.local("settings")?.unwrap_or_default();
        if settings.contribution.enabled && settings.relocation()?.is_some() {
            settings.contribution.enabled = false;
            db.set_local("settings", &settings)?;
        }
        db.set_cache_limit(u64::from(settings.max_cache_mib) * 1048576);
        db.set_disk_floor(settings.limits().guest.min_free_mib);
        db.clear_unreferenced_packages()?;
        // A one-time VM check can be interrupted before the first project
        // enrollment. Its default scratch root is still eligible for recovery.
        let default_scratch = home.join("guests");
        if default_scratch.is_dir() {
            kithrail_isolation::recover(&default_scratch)?;
        }
        if let Some(vm) = &settings.vm
            && vm.scratch != default_scratch
            && vm.scratch.is_dir()
        {
            kithrail_isolation::recover(&vm.scratch)?;
        }
        settings.attach_model_authority(&db, Some(&home))?;
        let adapters = adapters(&settings)?;
        let (signals, _) = broadcast::channel(256);
        let feed = db.local("activity")?.unwrap_or_default();
        let focus = focus::Focus::load(&db)?;
        let rt = Arc::new(Self {
            #[cfg(test)]
            test_publisher: Default::default(),
            sources: Default::default(),
            sign_in: Mutex::new(None),
            intake_lock: tokio::sync::Mutex::new(()),
            warm: tokio::sync::Mutex::new(None),
            db,
            peer: peer.map(Arc::new),
            home,
            state: Mutex::new(Inner {
                offer: None,
                installation: None,
                progress: Map::new(),
                inflight: Default::default(),
                settings,
                adapters,
                health: Health::pending(),
                feed,
                links: Map::new(),
                jobs: Map::new(),
                focus,
                last_focus: None,
                reservations: Default::default(),
                retry: Map::new(),
                workers: Map::new(),
                available: Map::new(),
                configuration: CancellationToken::new(),
            }),
            stop: CancellationToken::new(),
            signals,
            wake: Notify::new(),
            revision: AtomicU64::new(1),
        });
        rt.recover_offer()?;
        rt.orphans()?;
        rt.recover_trial()?;
        if let Err(error) = rt.import_introductions() {
            tracing::warn!(%error,"Unable to finish pending introductions");
        }
        Ok(rt)
    }
    fn orphans(&self) -> Result<()> {
        let who = self.db.identity().id();
        for p in self.db.projects()? {
            if self.db.charter(&p)?.current().grant(&who, now()).is_err() {
                continue;
            }
            let v = self.db.view(&p)?;
            for a in v.attempts.values().filter(|a| {
                v.agents.get(&a.agent).is_some_and(|w| w.node == who)
                    && a.epoch == v.epoch
                    && !a.suspended
                    && a.failure.is_none()
                    && a.result.is_none()
            }) {
                let _ = self.event(
                    &p,
                    Action::Checkpoint {
                        continued_from: None,
                        attempt: a.id.clone(),
                        summary: a.checkpoint.clone().unwrap_or_else(|| {
                            "Worker interrupted during restart. Recreate from pinned inputs.".into()
                        }),
                        artifact: a.artifact.clone(),
                        suspend: true,
                    },
                );
            }
        }
        Ok(())
    }
    pub fn event(&self, p: &str, action: Action) -> Result<Id> {
        let record = self.db.append(p, action)?;
        self.bump(p);
        Ok(record.hash())
    }
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
    pub fn bump(&self, p: &str) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        if !p.is_empty() {
            let _ = self.signals.send(network::Change::Local(p.to_owned()));
        }
        self.wake.notify_one();
    }
    fn activity(&self, p: &str, message: impl Into<String>, error: bool) {
        let mut text = message.into();
        kithrail_project::truncate(&mut text, 600);
        let mut inner = self.state.lock();
        if inner.feed.last().is_some_and(|v| {
            v.project == p && v.message == text && now().saturating_sub(v.time) < 60
        }) {
            return;
        }
        inner.feed.push(Activity {
            time: now(),
            project: p.into(),
            message: text,
            error,
        });
        if inner.feed.len() > 100 {
            inner.feed.remove(0);
        }
        let _ = self.db.set_local("activity", &inner.feed);
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    /// A claim, plan, review and supportive reply all use the same account
    /// ledger. Never hold a database lock over a provider request.
    async fn generate(
        self: &Arc<Self>,
        job: &Job,
        prompt: &Prompt,
        urgent: bool,
    ) -> Result<Completion> {
        self.generate_with_images(job, prompt, urgent, &[], None)
            .await
    }
    async fn generate_in(
        self: &Arc<Self>,
        guest: &mut kithrail_isolation::Session,
        job: &Job,
        prompt: &Prompt,
        urgent: bool,
    ) -> Result<Completion> {
        self.generate_with_images(job, prompt, urgent, &[], Some(guest))
            .await
    }
    async fn generate_with_images(
        self: &Arc<Self>,
        job: &Job,
        prompt: &Prompt,
        urgent: bool,
        images: &[kithrail_providers::Screenshot],
        mut guest: Option<&mut kithrail_isolation::Session>,
    ) -> Result<Completion> {
        if let Some(workspace) = guest.as_deref_mut() {
            workspace.require_live()?;
        }
        let provider = job.provider.as_ref().context("missing provider")?;
        let b = provider.binding().clone();
        let v = self.db.view(&job.project)?;
        self.permitted(job, &v)?;
        ensure!(
            !job.token.is_cancelled() && !self.stop.is_cancelled(),
            "job interrupted"
        );
        let max = self.state.lock().settings.max_tokens;
        ensure!(
            prompt.max_tokens <= max && prompt.max_tokens < b.context,
            "request exceeds owner token bound"
        );
        let binding = self.assigned(&v)?.scoped(&b);
        kithrail_providers::check_images(&binding, images)?;
        // Another model can use the last included unit between two turns.
        // A refused reservation made no request. Save the current draft and
        // let another eligible provider continue without charging a failure.
        let unavailable = |_: &anyhow::Error| {
            if b.payment.account().is_some() {
                job.token.cancel();
            }
        };
        let cost = exposure(&self.db, &b, urgent).inspect_err(unavailable)?;
        let batch = batch_limit(&b);
        let nonce = id();
        let mut window = kithrail_providers::WindowPolicy::default();
        let dispatched = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut _flight = None;
        if let Some(account) = b.payment.account() {
            let mut state = self.state.lock();
            ensure!(
                !job.token.is_cancelled()
                    && state
                        .settings
                        .bindings
                        .get(&b.id)
                        .is_some_and(|other| !other.disabled && other.payment == b.payment),
                "account changed during admission"
            );
            // A settings update or database contention can delay admission
            // across the owner's expiry. Never create a fresh hold then.
            b.payment
                .validate(b.endpoint.kind(), now())
                .inspect_err(unavailable)?;
            let ledger = if let Some(limit) = &batch {
                self.db
                    .reserve_batch(account, nonce.clone(), cost.clone(), urgent, limit)
            } else {
                self.db
                    .reserve(account, nonce.clone(), cost.clone(), urgent)
            }
            .inspect_err(unavailable)?;
            state.inflight.insert(nonce.clone());
            _flight = Some(ActiveCall(self, nonce.clone()));
            window = kithrail_providers::WindowPolicy {
                reserve: ledger.reserve_percent,
                emergency: ledger.emergency_percent,
                urgent,
            };
        }
        let meter = Arc::new(Mutex::new(None));
        let measured = meter.clone();
        let key_job = job.key.clone();
        {
            let mut state = self.state.lock();
            if state.jobs.contains_key(&job.key) {
                let progress = state.progress.entry(job.key.clone()).or_default();
                progress.turns = progress.turns.saturating_add(1);
                progress.response_bytes = 0;
                progress.phase = Some(if job.local() {
                    "Preparing local model"
                } else {
                    "Waiting for provider"
                });
                self.revision.fetch_add(1, Ordering::AcqRel);
            }
        }
        let started = dispatched.clone();
        let rt = Arc::downgrade(self);
        let key = b.id.clone();
        let account = b.payment.account().map(str::to_owned);
        let callback =
            Arc::new(move |event| {
                if let Some(rt) = rt.upgrade() {
                    match event {
                        Update::Dispatched => started.store(true, Ordering::Release),
                        Update::Text { delta } => {
                            if let Some(progress) = rt.state.lock().progress.get_mut(&key_job) {
                                let old = progress.response_bytes;
                                progress.response_bytes = old.saturating_add(delta.len() as u64);
                                progress.phase = Some("Generating");
                                if old == 0 || old / 128 != progress.response_bytes / 128 {
                                    rt.revision.fetch_add(1, Ordering::AcqRel);
                                }
                            }
                        }
                        Update::Usage { input, output } => *measured.lock() = Some((input, output)),
                        Update::LocalWorker {
                            process_id,
                            load_ms,
                        } => {
                            let mut inner = rt.state.lock();
                            inner.workers.insert(key.clone(), (process_id, load_ms));
                            if let Some(p) = inner.progress.get_mut(&key_job) {
                                p.phase = Some("Reading prompt");
                                rt.revision.fetch_add(1, Ordering::AcqRel);
                            }
                        }
                        Update::Available { available } => {
                            rt.state.lock().available.insert(key.clone(), available);
                        }
                        Update::Limits { status } => {
                            if let Some(account) = &account {
                                let state = rt.state.lock();
                                if state.settings.bindings.get(&key).is_some_and(|binding| {
                                    binding.payment.account() == Some(account)
                                }) {
                                    let _ = rt.observe_limits(account, &status);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            });
        let started = std::time::Instant::now();
        // A model response that depends on a lost workspace cannot be
        // applied. Stop that request, while retaining the job's bounded
        // failure accounting, saved edits and any unresolved billing hold.
        let mut lost_guest = false;
        let answer = if let Some(workspace) = guest {
            let cancel = job.token.child_token();
            let request = provider.inspect(prompt, images, &cancel, callback, window);
            tokio::pin!(request);
            tokio::select! {
                biased;
                reason = workspace.terminated() => {
                    lost_guest = true;
                    cancel.cancel();
                    // Give the adapter a bounded chance to stop and report usage.
                    let _ = tokio::time::timeout(Duration::from_secs(5), request).await;
                    Err(reason)
                }
                reply = &mut request => {
                    // Preserve a provider-initiated interruption as a pause.
                    // Only expiry above is local to the workspace attempt.
                    if cancel.is_cancelled() {
                        job.token.cancel();
                    }
                    reply
                },
            }
        } else {
            provider
                .inspect(prompt, images, &job.token, callback, window)
                .await
        };
        let reported = answer
            .as_ref()
            .ok()
            .map(|r| (r.input, r.output))
            .or(*meter.lock());
        let (input, output) = reported.unwrap_or_default();
        let peak_mib = answer.as_ref().map_or(0, |r| r.peak_mib);
        let millis = started.elapsed().as_millis() as u64;
        if let Some(p) = self.state.lock().progress.get_mut(&job.key) {
            p.phase = None;
            p.usage.input = p.usage.input.saturating_add(input);
            p.usage.output = p.usage.output.saturating_add(output);
            p.usage.millis = p.usage.millis.saturating_add(millis);
            p.usage.peak_mib = p.usage.peak_mib.max(peak_mib);
        }
        if answer
            .as_ref()
            .is_err_and(|e| e.is::<kithrail_inference::ModelMemory>())
        {
            job.token.cancel();
            self.state.lock().defer_for_memory(
                &b.id,
                now() + 90,
                matches!(job.op, Operation::Connect),
            );
            self.activity(
                &job.project,
                format!(
                    "{} is waiting for free memory. Other workers remain eligible.",
                    b.model
                ),
                false,
            );
        }
        let cancelled = job.token.is_cancelled();
        let stats = kithrail_store::ModelUsage {
            agent: workflow::identity(&self.db.identity().id(), &b),
            provider: b.endpoint.kind().into(),
            model: b.model.clone(),
            activity: job.label().into(),
            input,
            output,
            millis,
            peak_mib,
            failures: u64::from(answer.is_err() && !cancelled),
            interruptions: u64::from(cancelled),
            unreported: u64::from(input == 0 && output == 0),
            ..Default::default()
        };
        // Include failed or interrupted requests that reached the provider.
        // Failed preflight checks remain local diagnostics, never token calls.
        let billed = b
            .payment
            .account()
            .filter(|_| answer.is_ok() || dispatched.load(Ordering::Acquire));
        if self
            .db
            .record_dispatch(&job.project, stats, billed)
            .is_err()
        {
            self.activity(&job.project, "Could not record local model usage.", true);
        }
        if let Some(account) = b.payment.account() {
            // A successfully completed included invocation consumes one unit.
            // Metered charges and interrupted operations await reconciliation.
            if answer.is_err() && !dispatched.load(Ordering::Acquire) {
                // A failed credential or quota check never reached a paid turn.
                // Keep every possibly sent request held until an actual report.
                if batch.is_some() {
                    self.db.finish_batch_call(account, &nonce, false)?;
                } else {
                    self.db.settle(account, &nonce, &Default::default())?;
                }
                if lost_guest {
                    return answer;
                }
                self.state
                    .lock()
                    .retry
                    .insert(format!("provider/{}", b.id), now() + 90);
                self.activity(
                    &job.project,
                    format!(
                        "{} unavailable before dispatch. Checking other eligible workers.",
                        b.model
                    ),
                    true,
                );
                job.token.cancel();
            } else if answer.is_ok() && cost.micros == 0 {
                self.db.settle(account, &nonce, &cost)?;
            } else if answer.is_err() || cancelled || batch.is_none() {
                self.activity(
                    &job.project,
                    format!("Billing reservation {nonce} awaits reconciliation."),
                    false,
                );
            }
        }
        let result = answer?;
        ensure!(!job.token.is_cancelled(), "job interrupted");
        self.permitted(job, &self.db.view(&job.project)?)?;
        if let (Some(limit), Some(account)) = (batch, b.payment.account()) {
            // This advances only the invocation count. The full hard cap stays
            // held. A lost response or a crash before this point blocks reuse.
            let ledger = self.db.finish_batch_call(account, &nonce, true)?;
            if ledger.outstanding[&nonce].units == u64::from(limit.calls) {
                self.activity(
                    &job.project,
                    format!("Billing reservation {nonce} awaits reconciliation."),
                    false,
                );
            }
        }
        Ok(result)
    }

    fn permitted(&self, job: &Job, v: &View) -> Result<()> {
        ensure!(
            !self.stop.is_cancelled()
                && !job.token.is_cancelled()
                && !v.paused
                && job.spec == digest(&v.spec)
                && job.epoch == v.epoch,
            "workspace authorization changed"
        );
        let charter = self.db.charter(&job.project)?;
        let policy = charter.current();
        ensure!(policy.epoch == v.epoch, "policy is changing");
        let grant = policy.execution_grant(&self.db.identity().id(), now())?;
        let assignment = self.assigned(v)?;
        if let Operation::Reproduce { candidate } = &job.op {
            ensure!(
                v.candidates
                    .get(candidate)
                    .is_some_and(|c| v.needs_witness(c)
                        && c.independent_witness(policy, &v.agents, &self.db.identity().id())),
                "reproduction is no longer needed or requires a different witness"
            );
        }
        if matches!(
            job.op,
            Operation::Validate { .. } | Operation::Reproduce { .. }
        ) {
            ensure!(
                grant.trusted
                    && (assignment.validation
                        || self
                            .state
                            .lock()
                            .offer
                            .as_ref()
                            .is_some_and(|o| o.accepts(job) && o.covers(v))),
                "candidate validation not granted on this device"
            );
        }
        if let Some(provider) = &job.provider {
            let b = provider.binding();
            ensure!(
                providers::personal_allowed(&b.endpoint, policy, &self.db.identity().id()),
                "personal Claude Code access is unavailable for delegated work"
            );
            let current = {
                let state = self.state.lock();
                state.settings.check_binding(b, &v.spec)?;
                state
                    .settings
                    .bindings
                    .get(&b.id)
                    .cloned()
                    .context("model withdrawn")?
            };
            ensure!(
                current.projects.contains(&v.project)
                    && !current.disabled
                    && current.endpoint.kind() == b.endpoint.kind()
                    && current.model == b.model
                    && v.spec.allowed_providers.contains(b.endpoint.kind()),
                "model not granted to this project"
            );
            let roles = assignment.scoped(&current).skills;
            let allowed = match &job.op {
                Operation::Connect => true,
                Operation::BenchmarkEdits { .. } => job.local() && roles.contains("implement"),
                Operation::Benchmark { review, .. } => {
                    job.local()
                        && if *review {
                            grant.trusted && roles.contains("review")
                        } else {
                            !roles.is_empty()
                        }
                }
                Operation::Plan { .. } => roles.contains("plan") || roles.contains("classify"),
                Operation::Implement { .. } => {
                    policy.author_identified(&self.db.identity().id())
                        && v.tasks
                            .get(job.task_id()?)
                            .is_some_and(|t| t.work.can_implement(&roles))
                }
                Operation::Review { .. } => grant.trusted && roles.contains("review"),
                Operation::Assist { message } => {
                    policy.author_identified(&self.db.identity().id())
                        && roles.contains("assist")
                        && v.unanswered().into_iter().any(|m| {
                            &m.id == message
                                && m.agent != job.agent
                                && (m.target.is_none() || m.target == job.agent)
                        })
                }
                Operation::Discover { basis } => {
                    assignment.discover
                        && roles.contains("discover")
                        && v.discovery_basis().as_ref() == Some(basis)
                }
                _ => false,
            };
            ensure!(
                allowed,
                "this operation is outside the current project access"
            );
        }
        if let Operation::Validate { candidate } | Operation::Review { candidate } = &job.op {
            let c = v
                .candidates
                .get(candidate)
                .context("candidate is no longer available")?;
            ensure!(
                c.independent(policy, &v.agents, &self.db.identity().id()),
                "review requires a different verified operator"
            );
            if matches!(job.op, Operation::Validate { .. }) {
                ensure!(
                    c.allows_validation_on(&v.agents, &self.db.identity().id()),
                    "a different validation device is required for this change"
                );
            }
        }
        if let Some(task) = job.task.as_ref() {
            let t = v.tasks.get(task).context("task removed")?;
            ensure!(
                !matches!(
                    v.state(t, now()),
                    State::Superseded | State::Completed | State::Cancelled | State::Blocked
                ),
                "task is no longer active"
            );
        }
        let guard = self.state.lock();
        ensure!(
            guard
                .offer
                .as_ref()
                .is_none_or(|o| o.accepts(job) && o.covers(v)),
            "outside the volunteer offer"
        );
        if let Some(reason) = job.blocked(&guard.execution_rules(), &guard.health, now()) {
            bail!(reason)
        }
        Ok(())
    }

    fn pressure(&self, mut health: Health) -> Vec<Arc<dyn Provider>> {
        self.expire_offer();
        let mut state = self.state.lock();
        // A temporary offer runs with regular contributions disabled. Use
        // its effective rules for cooldowns as well as the initial stop.
        let effective = state.execution_rules();
        health.track_pressure(&state.health, &effective, std::time::Instant::now());
        state.health = health;
        state.interrupt_unsafe_test();
        let config = &effective;
        if config.enabled
            && config.max_cpu_percent < 100
            && state.health.cpu_pct >= config.max_cpu_percent
            && state
                .jobs
                .values()
                .any(|j| j.local() && !j.token.is_cancelled())
        {
            for provider in state.adapters.values() {
                provider.cpu_interrupted();
            }
        }
        // All work still honors the node-wide recovery window. Give other
        // models a chance to run before retrying a memory-heavy load. A
        // cancelled VM step alone tells us nothing about model memory.
        let at = now();
        let mut limited = vec![];
        let mut interrupted_connections = Vec::new();
        let mut interrupted_reviews = Vec::new();
        for job in state.jobs.values() {
            if let Some(reason) = job.blocked(config, &state.health, at) {
                let generating = job.local()
                    && !job.token.is_cancelled()
                    && state
                        .progress
                        .get(&job.key)
                        .is_some_and(|p| p.phase.is_some());
                if generating
                    && matches!(job.op, Operation::Review { .. })
                    && matches!(reason, Contribution::CPU_LIMIT | Contribution::GPU_LIMIT)
                {
                    interrupted_reviews.push(job.key.clone());
                }
                if state.health.memory_retry_secs > 0
                    && generating
                    && let Some(p) = &job.provider
                {
                    let b = p.binding();
                    limited.push((
                        job.project.clone(),
                        b.id.clone(),
                        b.model.clone(),
                        matches!(job.op, Operation::Connect),
                    ));
                } else if matches!(job.op, Operation::Connect)
                    && job.local()
                    && !job.token.is_cancelled()
                    && (state.health.cpu_pressure.is_some() || state.health.gpu_pressure.is_some())
                    && let Some(binding) = job.binding_id()
                {
                    interrupted_connections.push(binding.to_owned());
                }
                job.token.cancel();
            }
        }
        let blocked = config.blocked(&state.health, at, true).is_some();
        let unload = state
            .adapters
            .values()
            .filter(|p| matches!(p.binding().endpoint, Endpoint::Local { .. }) && blocked)
            .cloned()
            .collect();
        let until = at + (2 * u64::from(state.health.memory_retry_secs)).max(90);
        for key in interrupted_reviews {
            workflow::review_retry::interrupted(&mut state.retry, &key, at);
        }
        for id in interrupted_connections {
            state
                .retry
                .insert(format!("interrupted-connect/{id}"), at + 120);
        }
        for (_, id, _, connecting) in &limited {
            state.defer_for_memory(id, until, *connecting);
        }
        drop(state);
        for (project, _, model, _) in limited {
            self.activity(&project,format!("{model} paused under memory pressure. Other models can work once the computer recovers."),false);
        }
        unload
    }
    async fn monitor(self: Arc<Self>) {
        self.monitor_with(|stage| {
            // Linux's NVML handle is thread-affine. Construct, sample and drop it
            // on the same thread even if the async coordinator moves between cores.
            let mut monitor = None;
            move || {
                let record = |step| *stage.lock() = step;
                if monitor.is_none() {
                    monitor = Monitor::new_observed(record).ok();
                }
                let Some(sensor) = monitor.as_mut() else {
                    return Health::pending();
                };
                let reading = sensor.sample_observed(record);
                record("delivery");
                reading
            }
        })
        .await;
    }
    async fn monitor_with<F, S>(self: Arc<Self>, make_sampler: F)
    where
        F: FnOnce(Arc<Mutex<&'static str>>) -> S + Send + 'static,
        S: FnMut() -> Health + 'static,
    {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<tokio::sync::oneshot::Sender<Health>>(1);
        let stage = Arc::new(Mutex::new("startup"));
        let worker_stage = stage.clone();
        let worker = std::thread::Builder::new()
            .name("kithrail-sensors".into())
            .spawn(move || {
                let mut sample = make_sampler(worker_stage);
                while let Some(response) = rx.blocking_recv() {
                    let _ = response.send(sample());
                }
            });
        if let Err(error) = worker {
            tracing::error!(%error,"resource monitor unavailable");
            for p in self.pressure(Health::pending()) {
                p.unload().await;
            }
            return;
        }
        let mut interval = tokio::time::interval(Duration::from_millis(750));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut unavailable = false;
        loop {
            tokio::select! {_ = self.stop.cancelled()=>return,_ =interval.tick()=>{}}
            *stage.lock() = "request";
            let (request, mut reading) = tokio::sync::oneshot::channel();
            let started = std::time::Instant::now();
            let _ = tx.send(request).await;
            let limit = Duration::from_millis(700);
            let result = tokio::time::timeout(limit, &mut reading).await;
            let health = match result {
                // A busy executor can poll the reply after both it and the
                // timer became ready. Never dispatch on a stale reading.
                Ok(Ok(h)) if started.elapsed() < limit && h.total_mib > 0 => {
                    unavailable = false;
                    h
                }
                other => {
                    if !unavailable {
                        tracing::warn!(stage = *stage.lock(), "fresh resource reading unavailable");
                        unavailable = true;
                    }
                    // Missing samples stop dispatch. Keep at most one outstanding
                    // read, and let daemon shutdown bypass a hung hardware driver.
                    for p in self.pressure(Health::pending()) {
                        p.unload().await;
                    }
                    self.wake.notify_one();
                    match other {
                        Ok(Err(_)) => return,
                        Ok(Ok(_)) => continue,
                        Err(_) => {}
                    }
                    tokio::select! {_ = self.stop.cancelled()=>return, value=reading=>if value.is_err(){return}}
                    continue;
                }
            };
            for p in self.pressure(health) {
                p.unload().await;
            }
            self.trim_idle_worker(false).await;
            self.wake.notify_one();
        }
    }
    pub async fn run(self: Arc<Self>) -> Result<()> {
        let subscriptions = tokio::spawn(self.clone().watch_subscription());
        let monitor = tokio::spawn(self.clone().monitor());
        let network = tokio::spawn(self.clone().synchronize());
        let intake = tokio::spawn(self.clone().watch_intake());
        let trials = tokio::spawn(self.clone().watch_trials());
        let mut expire = tokio::time::interval(Duration::from_secs(10));
        expire.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut collect = tokio::time::interval(Duration::from_secs(900));
        collect.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _=self.stop.cancelled()=>break,
                _=self.wake.notified()=>{},
                _=expire.tick()=>{
                    let rt=self.clone();
                    let result=tokio::task::spawn_blocking(move||->Result<()>{
                        for p in rt.db.projects()?{
                            match rt.db.expire_grants(&p){
                                Ok(true)=>{
                                    rt.interrupt_obsolete(&p);
                                    rt.activity(&p,"Expired membership removed and project key rotated.",false);
                                    rt.bump(&p);
                                }
                                Ok(false)=>{}
                                Err(_)=>rt.activity(&p,"Could not rotate the project key after membership expiry.",true),
                            }
                        }
                        Ok(())
                    }).await;
                    if !matches!(result,Ok(Ok(()))){self.activity("","Could not check membership expiry.",true);}
                }
                _=collect.tick()=>{
                    let db=self.db.clone();
                    let result=tokio::task::spawn_blocking(move||->Result<()>{
                        for p in db.projects()?{db.collect_unreferenced(&p,&Default::default())?;}
                        Ok(())
                    }).await;
                    if !matches!(result,Ok(Ok(()))){self.activity("","Could not reclaim unused artifact storage",true);}
                },
                _=tokio::time::sleep(Duration::from_secs(3))=>{}
            }
            if let Err(e) = self.dispatch() {
                self.activity("", e.to_string(), true);
            }
        }
        {
            let state = self.state.lock();
            state.configuration.cancel();
            for job in state.jobs.values() {
                job.token.cancel();
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while {
                let state = self.state.lock();
                !state.jobs.is_empty() || state.testing_hardware()
            } {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        self.trim_idle_worker(true).await;
        trials.abort();
        monitor.abort();
        subscriptions.abort();
        network.abort();
        intake.abort();
        if let Some(peer) = &self.peer {
            peer.close().await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
