//! Dashboard projections expose permitted organization state. They never
//! include paths to keys, vault material, private messages between other peers,
//! or unredacted third-party errors.
use super::*;
mod coverage;
mod efficiency;
pub(crate) mod network_activity;
mod review;
mod subscriptions;
#[cfg(test)]
mod tests;
use crate::workflow::{capacity, identity};
use kithrail_inference::Contribution;
use kithrail_scheduler::{Bid, ProjectHistory};
use std::collections::BTreeSet;

#[derive(Serialize)]
struct PeerStatus {
    endpoint: Id,
    online: bool,
    last_sync: u64,
}

#[derive(Serialize)]
pub struct ProjectSummary {
    pub id: Id,
    pub name: String,
    /// A joined project can have an empty event queue before its first spec arrives.
    pub spec_ready: bool,
    pub pending: usize,
    pub tasks: usize,
    pub done: usize,
    pub paused: bool,
    pub role: Role,
    pub coverage: coverage::Coverage,
}
#[derive(Serialize, Deserialize, Default, Debug)]
pub struct Outcomes {
    pub objectives: u64,
    pub first_pass: u64,
    pub accepted: u64,
    pub regressions: u64,
    pub duplicate_attempts: u64,
    pub tokens: u64,
    pub duration_ms: u64,
    pub review_count: u64,
    pub accurate_reviews: u64,
    #[serde(default)]
    pub confirmed_rejections: u64,
    pub recovered: u64,
    pub disk_mib: u64,
}
impl Outcomes {
    fn measure(v: &View, stats: &Map<kithrail_scheduler::Experience>) -> Self {
        let mut out = Self::default();
        for o in v.objectives.values() {
            if o.planned
                && v.goal_problem(o).is_none()
                && v.tasks
                    .values()
                    .filter(|t| t.objective == o.id && t.revision == o.revision)
                    .all(|t| t.accepted.is_some())
            {
                out.objectives += 1;
            }
        }
        for exp in stats.values() {
            let s = &exp.personal;
            out.accepted += s.accepted;
            out.first_pass += s.first_pass;
            out.regressions += s.reopened;
            out.review_count += s.reviews;
            out.accurate_reviews += s.accurate;
            out.confirmed_rejections += s.confirmed_rejections;
        }
        for t in v.tasks.values() {
            let mut results = 0u64;
            let mut suspended = false;
            for a in v.attempts.values().filter(|a| a.task == t.id) {
                out.tokens = out
                    .tokens
                    .saturating_add(a.usage.input)
                    .saturating_add(a.usage.output);
                out.duration_ms = out.duration_ms.saturating_add(a.usage.millis);
                out.disk_mib = out.disk_mib.saturating_add(a.usage.disk_mib);
                suspended |= a.suspended;
                if a.result.as_ref().is_some_and(|k| {
                    !matches!(
                        v.candidates[k].gate(v.epoch, &v.spec),
                        Gate::Failed | Gate::Rejected | Gate::Stale
                    )
                }) {
                    results += 1;
                }
            }
            out.duplicate_attempts += results.saturating_sub(1);
            if suspended && results > 0 {
                out.recovered += 1;
            }
        }
        out
    }
}

#[derive(Default)]
struct BidPreview {
    offers: Vec<Bid>,
    retry_ready: BTreeSet<Id>,
}

impl BidPreview {
    // Each priority group has its own display limit. Keep a task-level signal
    // for retries after all eligibility checks, even beyond the displayed bids.
    fn add(&mut self, bids: Vec<Bid>, view: &View, states: &Map<State>) {
        for (index, bid) in bids.into_iter().enumerate() {
            if states.get(&bid.task) == Some(&State::Suspended)
                || view.recovery_points.contains_key(&bid.task)
            {
                self.retry_ready.insert(bid.task.clone());
            }
            if index < 128 {
                self.offers.push(bid);
            }
        }
    }
}

// Keep identity, status, titles and approval counts visible on the board.
// The signed state and scheduling data remain complete. Only the disposable
// projection sent to the UI drops large, inactive detail fields.
fn compact_details(view: &mut View, focus: Option<&str>) -> Map<usize> {
    let mut passed = Map::new();
    let task = focus
        .and_then(|id| view.candidates.get(id).map(|c| c.task.as_str()))
        .or(focus);
    for t in view.tasks.values_mut() {
        if Some(t.id.as_str()) != task {
            t.work.criteria.clear();
        }
    }
    for a in view.attempts.values_mut() {
        if Some(a.task.as_str()) != task {
            a.checkpoint = None;
            if let Some(s) = a.failure.as_mut() {
                kithrail_project::truncate(s, 160);
            }
        }
    }
    for c in view.candidates.values_mut() {
        if Some(c.id.as_str()) == focus {
            continue;
        }
        passed.insert(c.id.clone(), c.checks.iter().filter(|r| r.passed).count());
        c.weights.clear();
        c.checks.clear();
        c.staged.clear();
        c.receipts.clear();
        c.adopted.clear();
        c.visual = None;
        for ballot in c.reviews.values_mut() {
            ballot.evidence.clear();
            ballot.reruns.clear();
        }
    }
    if let Some(s) = &mut view.snapshot {
        s.chunks.clear();
    }
    view.publication_order.clear();
    passed
}

impl Runtime {
    pub fn dashboard(&self, selected: Option<&str>) -> Result<Value> {
        self.dashboard_focused(selected, None)
    }
    pub(crate) fn dashboard_focused(
        &self,
        selected: Option<&str>,
        focus: Option<&str>,
    ) -> Result<Value> {
        self.dashboard_snapshot(selected, focus, false)
    }

    // The additional timestamps are local input to the workforce projection.
    // They are never included in a dashboard response or synchronized view.
    pub(crate) fn fleet_dashboard(&self, selected: Option<&str>) -> Result<Value> {
        self.dashboard_snapshot(selected, None, true)
    }

    fn dashboard_snapshot(
        &self,
        selected: Option<&str>,
        focus: Option<&str>,
        workforce: bool,
    ) -> Result<Value> {
        ensure!(
            focus.is_none_or(|s| s.len() <= 512),
            "invalid task or candidate ID"
        );
        let mut compact = false;
        let (
            settings,
            health,
            jobs,
            reservations,
            allocation,
            last_focus,
            mut links,
            available,
            activity,
            workers,
            adapters,
            testing_hardware,
            preparing,
            progress,
            retry,
        ) = {
            let i = self.state.lock();
            (
                i.settings.clone(),
                if i.fresh_reading(now()) {
                    i.health.clone()
                } else {
                    Health::pending()
                },
                i.jobs.clone(),
                i.reservations.clone(),
                i.focus.clone(),
                i.last_focus.clone(),
                i.links.clone(),
                i.available.clone(),
                i.feed.clone(),
                i.workers.clone(),
                i.adapters.keys().cloned().collect::<BTreeSet<_>>(),
                i.testing_hardware(),
                i.installation
                    .as_ref()
                    .filter(|i| i.kind == "cargo")
                    .map(|i| i.project.clone()),
                i.progress.clone(),
                i.retry.clone(),
            )
        };
        let node = self.db.identity().id();
        let mut projects = vec![];
        let mut allocation_preview = focus::Preview::default();
        let projected_at = now();
        let allowances: Map<_> = settings
            .bindings
            .iter()
            .map(|(id, b)| (id.clone(), coverage::Allowance::inspect(&self.db, b)))
            .collect();
        let inventory = coverage::Inventory {
            node: &node,
            settings: &settings,
            adapters: &adapters,
            allowances: &allowances,
            retry: &retry,
            at: projected_at,
        };
        let mut selected_view = None;
        let mut selected_policy = None;
        let mut selected_setup = None;
        let mut peer_work = Vec::new();
        let mut screening = trials::ReviewRestrictions::default();
        let mut local_roles = BTreeSet::new();
        let mut validation = false;
        let mut peers = Map::<PeerStatus>::new();
        let mut visible_links = BTreeSet::new();
        for p in self.db.projects()? {
            let charter = self.db.charter(&p)?;
            let policy = charter.current();
            let Ok(grant) = policy.grant(&node, now()) else {
                continue;
            };
            let (view, bytes) = self.db.view_and_size(&p)?;
            let current: Vec<_> = view
                .tasks
                .values()
                .filter(|t| !matches!(view.state(t, now()), State::Cancelled | State::Superseded))
                .collect();
            let pending = self.db.pending(&p)?;
            let reason = focus::skipped(&settings, &view, grant, pending);
            let setup = if reason.is_none() {
                workflow::setup::Hold::active(&self.db, &p, &settings.projects[&p], projected_at)
                    .map(workflow::setup::Hold::message)
            } else {
                None
            };
            let activity = coordination::Peers::read(&links, &view, policy).activity(&view, policy);
            allocation_preview.observe(
                &view,
                &allocation.policy,
                &jobs,
                &activity,
                projected_at,
                reason.or(setup),
            );
            let local_screening = self.review_restrictions(&view, &settings);
            let coverage = inventory.inspect(&view, grant, policy, &local_screening);
            let select = selected == Some(p.as_str()) || selected_view.is_none();
            if select {
                selected_setup = setup;
                peer_work = activity.reports;
                validation = coverage.validation;
                screening = local_screening;
                local_roles = coverage.available.clone();
            }
            projects.push(ProjectSummary {
                id: p.clone(),
                name: if view.spec.name.is_empty() {
                    "Syncing project".into()
                } else {
                    view.spec.name.clone()
                },
                role: grant.role,
                spec_ready: view.spec.version != 0,
                coverage,
                pending,
                paused: view.paused,
                tasks: current.len(),
                done: current.iter().filter(|t| t.accepted.is_some()).count(),
            });
            // Presence spans shared projects. Reviews and work still consult
            // the individual links, restricted to current memberships.
            for member in policy.grants.values().filter(|g| g.active(projected_at)) {
                let device = &member.device;
                let peer = peers
                    .entry(device.id.clone())
                    .or_insert_with(|| PeerStatus {
                        endpoint: device.endpoint.clone(),
                        online: device.id == node,
                        last_sync: 0,
                    });
                let key = format!("{p}/{}", device.endpoint);
                if let Some(link) = links.get(&key)
                    && link.project == p
                    && link.endpoint == device.endpoint
                {
                    peer.online |= link.online && projected_at.saturating_sub(link.last_sync) < 60;
                    peer.last_sync = peer.last_sync.max(link.last_sync);
                    visible_links.insert(key);
                }
            }
            if select {
                compact = bytes > 2 * 1024 * 1024;
                selected_policy = Some(policy.clone());
                selected_view = Some(view);
            }
        }
        let dispatch_hold = selected_view.as_ref().and_then(|v| {
            if !allocation.policy.projects.includes(&v.project) {
                Some("Outside project focus on this computer")
            } else if preparing.as_ref() == Some(&v.project) {
                Some("Preparing the offline registry")
            } else if testing_hardware {
                Some("Testing this computer")
            } else if jobs.values().any(|j| {
                matches!(
                    j.op,
                    Operation::Baseline
                        | Operation::Benchmark { .. }
                        | Operation::BenchmarkEdits { .. }
                )
            }) {
                Some("A baseline or benchmark is running on this computer")
            } else {
                selected_setup
            }
        });
        let project_focus = allocation_preview.report(&node, allocation, last_focus);
        links.retain(|key, _| visible_links.contains(key));
        let mut history = vec![];
        let mut reviewed_at = Map::<u64>::new();
        let mut states = Map::new();
        let mut active_attempts = Map::new();
        let mut preferred_candidates = Map::new();
        let mut gates = Map::new();
        let mut stats = Map::new();
        let mut fit = Map::new();
        let model_usage = selected_view
            .as_ref()
            .map(|v| self.db.generation_stats(&v.project))
            .transpose()?
            .unwrap_or_default();
        let mut review_queue = Map::new();
        let mut validation_queue = Map::new();
        let mut pending_evidence = Map::new();
        let mut goal_status = Map::new();
        let mut preview = BidPreview::default();
        let mut exploration_status = Value::Null;
        let mut waiting = Map::<Vec<String>>::new();
        let mut work_retries = Map::<u64>::new();
        let mut measurements = Outcomes::default();
        let mut enrolled = false;
        let mut shared_sources = false;
        let guest = settings
            .vm
            .clone()
            .or_else(|| self.bundled_vm(&settings.guest_defaults).ok());
        let guest_issue = guest.as_ref().and_then(doctor::guest_issue);
        let guest_tools = guest.as_ref().map(|vm| vm.inventory()).unwrap_or_default();
        let resource_limits = settings.limits();
        let guest_gaps = selected_view
            .as_ref()
            .map(|v| {
                guest.as_ref().map_or_else(
                    || resource_limits.guest.gaps(&v.spec, &guest_tools),
                    |config| config.gaps(&v.spec),
                )
            })
            .unwrap_or_default();
        let cargo_problem = selected_view
            .as_ref()
            .map(|v| self.cargo_problem(v))
            .transpose()?
            .flatten();
        let compatible = selected_view.is_some()
            && cargo_problem.is_none()
            && settings.vm.is_some()
            && guest_issue.is_none()
            && guest_gaps.is_empty();
        if let Some(v) = &selected_view {
            if self.db.pending(&v.project)? == 0 {
                for record in self.db.recent_bounded(&v.project, 80, 1024 * 1024)? {
                    let hash = record.hash();
                    // Reuse this bounded read. A short review can start and
                    // finish entirely between two workforce observations.
                    if workforce
                        && let Some(reviewer) =
                            crate::fleet::local_review(v, &node, &record, &hash, projected_at)
                    {
                        let last = reviewed_at.entry(reviewer.to_owned()).or_default();
                        *last = (*last).max(record.value.time);
                    }
                    if let Some(row) = HistoryRow::from_event(v, record.value, hash) {
                        history.push(row);
                    }
                }
            }
            let at = now();
            for (id, t) in &v.tasks {
                let state = v.state(t, at);
                states.insert(id.clone(), state);
                if matches!(state, State::Claimed | State::Running)
                    && let Some(a) = v.active(id, at)
                {
                    active_attempts.insert(id.clone(), a.id.clone());
                }
                let preferred = match state {
                    State::Completed => t.accepted.as_ref(),
                    State::Integration => v.winner(id).map(|c| &c.id),
                    State::Validation | State::Review | State::Rejected => v
                        .candidates
                        .values()
                        .filter(|c| c.task == *id && c.round == t.round)
                        .filter(|c| match state {
                            State::Review => matches!(
                                c.gate(v.epoch, &v.spec),
                                Gate::Review | Gate::Visual | Gate::Permission
                            ),
                            State::Rejected => {
                                matches!(c.gate(v.epoch, &v.spec), Gate::Rejected | Gate::Failed)
                            }
                            _ => c.gate(v.epoch, &v.spec) == Gate::Tests,
                        })
                        .max_by_key(|c| (c.created, &c.id))
                        .map(|c| &c.id),
                    _ => None,
                };
                if let Some(key) = preferred {
                    preferred_candidates.insert(id.clone(), key.clone());
                }
            }
            let inputs = workflow::Inputs::local(&self.db, v)?;
            goal_status = goals::summaries(v, &states, &preferred_candidates, &inputs);
            shared_sources = inputs.snapshot(v)
                && self.db.pending(&v.project)? == 0
                && v.snapshot.as_ref().is_some_and(|s| {
                    s.bytes <= u64::from(settings.max_cache_mib) * 1048576
                        && v.publication_path(&s.spec).is_ok()
                });
            let waiting_snapshot = settings
                .projects
                .get(&v.project)
                .is_some_and(|a| a.replicated_input)
                && !inputs.snapshot(v);
            let executing = self.state.lock().dispatch_settings();
            let holds = ReviewHolds::read(&self.db, &v.project)?;
            let reviews = review::ReviewContext {
                holds: &holds,
                screening: &screening,
                dispatch_hold,
                compatible,
                inputs: &inputs,
                waiting_snapshot,
                node: &node,
                policy: selected_policy.as_ref().context("missing project policy")?,
                view: v,
                settings: &executing,
                jobs: &jobs,
                remaining: reservations
                    .remaining(reservations::Load::available(&executing, &health)),
                retry: &retry,
                links: &links,
                health: &health,
                db: &self.db,
                pending: self.db.pending(&v.project)? > 0,
                at: now(),
            };
            for (id, c) in &v.candidates {
                let gate = c.gate(v.epoch, &v.spec);
                let active = v
                    .tasks
                    .get(&c.task)
                    .is_some_and(|task| workflow::active_candidate(task, c, || states[&c.task]));
                if active
                    && gate == Gate::Tests
                    && (!compact
                        || focus == Some(id.as_str())
                        || preferred_candidates.get(&c.task) == Some(id))
                {
                    validation_queue.insert(id.clone(), reviews.validation(c));
                }
                if active && gate == Gate::Review && (!compact || focus == Some(id.as_str())) {
                    review_queue.insert(id.clone(), reviews.queue(c));
                }
                if !compact || focus == Some(id.as_str()) {
                    let missing: Vec<_> = inputs.missing(v, c).cloned().collect();
                    if !missing.is_empty() {
                        pending_evidence.insert(id.clone(), missing);
                    }
                }
                gates.insert(id.clone(), gate);
            }
            let project_history = ProjectHistory::new(
                v,
                selected_policy.as_ref().context("missing project policy")?,
                &node,
                at,
            );
            for (id, a) in &v.agents {
                let history = project_history.experience(a, None);
                let binding = settings.bindings.values().find(|b| {
                    a.node == node && b.projects.contains(&v.project) && identity(&node, b) == *id
                });
                fit.insert(
                    id.clone(),
                    self.fit(
                        v,
                        id,
                        &history,
                        binding,
                        settings.max_tokens,
                        model_usage.iter().filter(|u| u.agent == *id),
                    )?,
                );
                stats.insert(id.clone(), history);
            }
            measurements = Outcomes::measure(v, &stats);
            let execution = selected_policy
                .as_ref()
                .is_some_and(|p| p.execution_grant(&node, now()).is_ok());
            enrolled = execution
                && settings
                    .projects
                    .get(&v.project)
                    .is_some_and(|a| a.covers(v));
            // Use the same two retry scopes as dispatch. A delayed agent
            // cannot bid. If another eligible worker is ready, the task can
            // still proceed unless the task itself is waiting for a retry.
            let deferred: Map<u64> = settings
                .bindings
                .values()
                .filter_map(|b| {
                    let until = retry.get(&format!("provider/{}", b.id))?;
                    (*until > at).then(|| (identity(&node, b), *until))
                })
                .collect();
            let held: Map<_> = settings
                .bindings
                .values()
                .filter_map(|b| {
                    reviews
                        .slot_hold(Some(b), workflow::Residency::Concurrent)
                        .map(|why| (identity(&node, b), why))
                })
                .collect();
            let mut implementation = workflow::ImplementationHolds::new(&self.db, &settings, &node);
            let (ticket, status) = self.state.lock().exploration.preview(&self.db, v)?;
            let mut exploration = kithrail_scheduler::exploration::Offers::new(v, ticket);
            exploration_status = status;
            for high in [true, false] {
                let mut agents = settings
                    .bindings
                    .values()
                    .filter_map(|b| {
                        if !adapters.contains(&b.id)
                            || !workflow::permitted(&settings, v, b)
                            || !providers::personal_allowed(
                                &b.endpoint,
                                selected_policy.as_ref()?,
                                &node,
                            )
                        {
                            return None;
                        }
                        let assignment = settings.projects.get(&v.project)?;
                        workflow::registered(v, assignment, b, &identity(&node, b)).map(|a| {
                            (
                                a.clone(),
                                capacity(&self.db, v, &settings, &health, b, high, compatible),
                            )
                        })
                    })
                    .collect::<Vec<_>>();
                for t in v
                    .tasks
                    .values()
                    .filter(|t| workflow::directed(t.priority) == high)
                {
                    use kithrail_scheduler::eligible;
                    let state = states[&t.id];
                    if !matches!(
                        state,
                        State::Ready | State::Reopened | State::Rejected | State::Suspended
                    ) {
                        continue;
                    }
                    let mut reasons = BTreeSet::new();
                    if v.paused {
                        reasons.insert("Project paused".to_owned());
                    } else if !execution {
                        reasons.insert("This computer has contributor access only".into());
                    } else if !enrolled {
                        reasons.insert(
                            "Approve the current project specification on this computer".into(),
                        );
                    } else if reviews.pending {
                        reasons.insert("Waiting for synchronization".into());
                    } else if v.spec.read_only_checkout() {
                        reasons.insert(workflow::READ_ONLY_CHECKOUT.into());
                    } else if let Some(reason) = dispatch_hold {
                        reasons.insert(reason.into());
                    } else if let Some(problem) = &guest_issue {
                        reasons.insert(problem.clone());
                    } else if let Some(problem) = guest_gaps.first() {
                        reasons.insert(format!(
                            "{} Check the environment in Projects.",
                            problem.detail
                        ));
                    } else if let Some(problem) = cargo_problem {
                        reasons.insert(problem.to_string());
                    } else if v.recovery(t).is_some() && !inputs.task(v, t) {
                        reasons.insert("Waiting for the saved draft, check results or dependency files to synchronize.".into());
                    } else if waiting_snapshot || !inputs.task(v, t) {
                        reasons.insert("Waiting for the signed snapshot or dependency artifacts. Check synchronization and local storage.".into());
                    } else if v.attempts_used(t) >= ROUND_LIMIT {
                        reasons.insert("Waiting for guidance after three work attempts".into());
                    } else if agents.is_empty() {
                        reasons.insert("Connect a worker to this project".into());
                    } else if !agents
                        .iter()
                        .any(|(a, _)| t.work.can_implement(&a.capabilities))
                    {
                        reasons.insert(
                            "Waiting for a worker authorized to make changes. Check project access in Workforce.".into(),
                        );
                    } else {
                        let mut next = None;
                        let mut slot_holds = BTreeSet::new();
                        // A planner or reviewer can never bid on an edit on
                        // that role alone. Keep the actual authors' reasons
                        // visible even when dozens of models are registered.
                        for (a, cap) in agents
                            .iter()
                            .filter(|(a, _)| t.work.can_implement(&a.capabilities))
                        {
                            let id = a.id();
                            if implementation.held(&v.project, &t.id, &id) {
                                reasons.insert(format!(
                                    "{} · Reconcile the previous subscription call for this task in Resources",
                                    a.profile.name
                                ));
                                continue;
                            }
                            let Err(why) = eligible(cap, a, t) else {
                                let until = deferred.get(&id).copied().unwrap_or(0);
                                next = Some(until.min(next.unwrap_or(u64::MAX)));
                                if until == 0 {
                                    if let Some(why) = held.get(&id) {
                                        slot_holds.insert(format!("{} · {why}", a.profile.name));
                                        continue;
                                    }
                                    slot_holds.clear();
                                    break;
                                }
                                continue;
                            };
                            let detail = match why {
                                "node policy" => settings
                                    .contribution
                                    .automatic_guest_blocked(&health, now(), a.provider == "local")
                                    .or_else(|| {
                                        let binding = settings
                                            .bindings
                                            .values()
                                            .find(|b| identity(&node, b) == a.id())?;
                                        workflow::accelerator_hold(
                                            &settings.contribution,
                                            &health,
                                            binding,
                                        )
                                    })
                                    .unwrap_or("Node unavailable")
                                    .into(),
                                "budget" if t.work.needs.seconds > cap.seconds => format!(
                                    "Estimated {} s exceeds the {} s guest limit",
                                    t.work.needs.seconds, cap.seconds
                                ),
                                "budget" if t.work.needs.context > a.context => {
                                    format!("Needs a context of {} tokens", t.work.needs.context)
                                }
                                "budget" => format!("Needs {} output tokens", t.work.needs.tokens),
                                "allowance" => {
                                    "No available allowance or enforceable spending bound".into()
                                }
                                "capability" => "Worker lacks permission for this work".into(),
                                "project access" => "Worker not enrolled".into(),
                                "resources" if t.work.needs.cores > cap.cores => {
                                    format!("Needs {} CPU cores", t.work.needs.cores)
                                }
                                "resources" if t.work.needs.gpu && !cap.gpu => {
                                    "Requires a GPU in the guest".into()
                                }
                                "resources" => {
                                    let needs = &t.work.needs;
                                    let limits = settings.vm.as_ref().map(|vm| &vm.limits);
                                    if limits.is_some_and(|l| l.memory_mib < needs.ram_mib) {
                                        format!(
                                            "Needs a guest with {} MiB of memory",
                                            needs.ram_mib
                                        )
                                    } else if limits.is_some_and(|l| l.disk_mib < needs.disk_mib) {
                                        format!(
                                            "Needs a guest with {} MiB of writable disk space",
                                            needs.disk_mib
                                        )
                                    } else {
                                        held.get(&a.id()).cloned().unwrap_or_else(|| {
                                            "Waiting for memory or disk space".into()
                                        })
                                    }
                                }
                                "architecture" => format!("Requires {}", t.work.needs.architecture),
                                "toolchain" => "Required toolchain missing".into(),
                                _ => "Compatible guest unavailable".into(),
                            };
                            reasons.insert(format!("{} · {detail}", a.profile.name));
                        }
                        if let Some(earliest) = next {
                            reasons = slot_holds;
                            let task_retry = retry
                                .get(&format!("{}/work/{}", v.project, t.id))
                                .copied()
                                .unwrap_or(0);
                            let until = task_retry.max(earliest);
                            if until > at {
                                reasons.clear();
                                work_retries.insert(t.id.clone(), until);
                                reasons.insert(format!(
                                    "Retry in {} s if resources are available",
                                    until - at
                                ));
                            }
                        }
                    }
                    if !reasons.is_empty() {
                        waiting.insert(t.id.clone(), reasons.into_iter().take(6).collect());
                    }
                }
                // Keep the retry deadlines for waiting tasks above. Dispatch
                // excludes delayed bindings before ranking authors and counting
                // independent reviewers, including review-only workers.
                agents.retain(|(a, _)| {
                    !settings.contribution.provider_slots.paused(&a.provider)
                        && !deferred.contains_key(&a.id())
                });
                let mut bids = exploration.queue(|slot| {
                    let mut bids = project_history.matched_queue(&agents, at, slot, &fit);
                    bids.retain(|bid| {
                        workflow::directed(v.tasks[&bid.task].priority) == high
                            && !implementation.held(&v.project, &bid.task, &bid.agent)
                    });
                    if let Some(policy) = selected_policy.as_ref() {
                        kithrail_scheduler::preserve_reviewers(
                            v,
                            policy,
                            &node,
                            &screening.capacity(&agents),
                            at,
                            &mut bids,
                        );
                    }
                    bids
                });
                bids.retain(|b| {
                    !waiting_snapshot
                        && !held.contains_key(&b.agent)
                        && !waiting.contains_key(&b.task)
                        && inputs.task(v, &v.tasks[&b.task])
                });
                exploration.preview(&mut bids);
                preview.add(bids, v, &states);
            }
        }
        let mut accounts = self.db.allowances()?;
        let subscription_holds = match (&selected_view, &selected_policy) {
            (Some(view), Some(policy)) => self.subscription_holds(
                view,
                policy,
                &settings,
                &accounts,
                subscriptions::Scope::Dashboard(&allowances),
            )?,
            _ => Default::default(),
        };
        let mut bindings = vec![];
        for (id, b) in &settings.bindings {
            if let Some(key) = b.payment.account() {
                accounts.entry(key.into()).or_default();
            }
            let agent = identity(&node, b);
            let budget = allowances[id];
            let funding_hold = if !budget.directed && !b.disabled {
                exposure(&self.db, b, true).err().map(|e| e.to_string())
            } else {
                None
            };
            let personal_blocked = selected_policy
                .as_ref()
                .is_some_and(|p| !providers::personal_allowed(&b.endpoint, p, &node));
            let registered = selected_view.as_ref().is_some_and(|v| {
                settings
                    .projects
                    .get(&v.project)
                    .is_some_and(|a| workflow::registered(v, a, b, &agent).is_some())
            });
            let local_roles = selected_view
                .as_ref()
                .and_then(|v| settings.projects.get(&v.project))
                .and_then(|a| a.grants.get(id))
                .unwrap_or(&b.skills);
            let retry_threads = self
                .state
                .lock()
                .adapters
                .get(id)
                .and_then(|p| p.retry_threads());
            let retry_at = retry.get(&format!("provider/{id}")).filter(|t| **t > now());
            let connect_retry_at = selected_view
                .as_ref()
                .filter(|_| !registered)
                .and_then(|v| {
                    workflow::load_retry::until(
                        &retry,
                        &format!("{}/connect/{id}", v.project),
                        now(),
                    )
                });
            bindings.push(json!({"retry_at":retry_at,"retry_threads":retry_threads,"id":id,"agent":agent,"registered":registered,"provider":b.endpoint.kind(),"model":b.model,"family":b.family,"context":b.context,
                "accelerator_hold":workflow::accelerator_hold(&settings.contribution,&health,b),"connect_retry_at":connect_retry_at,
                "personal_blocked":personal_blocked,"funding_hold":funding_hold,"skills":local_roles,"benchmark":self.measurement(&b.endpoint)?,
                "edit_benchmark":self.edit_measurement(&b.endpoint,settings.max_tokens)?,
                "review_benchmark":self.review_measurement(&b.endpoint,settings.max_tokens)?,"gpu":matches!(&b.endpoint,Endpoint::Local{worker} if worker.gpu),"disabled":b.disabled,"account":b.payment.account(),"budget":budget.general,"directed_budget":budget.directed,
                "load_ms":workers.get(id).map(|(_,millis)|*millis),"available":available.get(id),"projects":b.projects}));
        }
        let mut account_usage = Map::new();
        for (key, allowance) in &accounts {
            let tokens = self.db.account_usage(key)?.tokens;
            account_usage.insert(key.clone(), self.account_summary(key, allowance, tokens)?);
        }
        // A profile can be created without ever granting an allowance. Show
        // its measured usage without inventing a budget, grant or reservation.
        for key in ["codex-included", kithrail_providers::CLAUDE_PERSONAL] {
            if !accounts.contains_key(key) {
                let tokens = self.db.account_usage(key)?.tokens;
                if tokens.calls > 0 {
                    account_usage.insert(
                        key.to_owned(),
                        self.account_summary(key, &Default::default(), tokens)?,
                    );
                }
            }
        }
        let jobs=jobs.values().filter(|j|projects.iter().any(|p|j.project==p.id)).map(|j|json!({"reserved":reservations.for_job(&j.key),"progress":progress.get(&j.key),"key":j.key,"provider":j.provider_kind(),"project":j.project,"task":j.task,"agent":j.agent,"started":j.start,"label":j.label(),"operation":j.op})).collect::<Vec<_>>();
        let local_models = ollama::LocalModels::read(&self.db)?;
        let labels = local_models.labels();
        let models = &local_models.models;
        let active_spec = selected_view.as_ref().map(|v| &v.spec);
        let licenses = settings.license_report(active_spec, models);
        let installed: Vec<_> = models
            .iter()
            .filter(|model| {
                let local = self.model_storage(model);
                if local.is_ok_and(|p| doctor::weight_present(&p, model)) {
                    return true;
                }
                model.source.starts_with("https://")
                    && settings.bindings.values().any(|binding| {
                        let Endpoint::Local { worker } = &binding.endpoint else {
                            return false;
                        };
                        worker.model == model.name && doctor::weight_present(&worker.weights, model)
                    })
            })
            .map(|m| m.name.clone())
            .collect();
        let active: Vec<_> = activity
            .into_iter()
            .filter(|a| a.project.is_empty() || projects.iter().any(|p| p.id == a.project))
            .rev()
            .take(50)
            .collect();
        let storage = std::fs::read_dir(&self.home)?
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum::<u64>();
        let limits = &settings.contribution;
        let baseline = if enrolled && let Some(v) = &selected_view {
            self.baseline(v)?
        } else {
            None
        };
        let baseline_key = baseline
            .as_ref()
            .zip(selected_view.as_ref())
            .and_then(|(b, v)| b.draft_key(v));
        let vm=settings.vm.as_ref().map(|v|json!({"limits":v.limits,"free_mib":kithrail_isolation::free_mib(&v.scratch).ok(),"compatible":compatible}));
        let mut earlier_messages = false;
        let mut earlier_notes = false;
        // Commit to every signed decision ID, including those outside the
        // bounded first page. IDs are hashes of their project-scoped records.
        let decision_count = selected_view.as_ref().map_or(0, |v| v.knowledge.len());
        // Include reasons for older records too. A revision can make a
        // decision already open in the dashboard historical between pages.
        let decision_limits: Map<_> = selected_view
            .iter()
            .flat_map(|v| {
                v.knowledge.iter().filter_map(|(id, note)| {
                    v.decision_limit(note).map(|reason| (id.clone(), reason))
                })
            })
            .collect();
        let decision_digest = selected_view.as_ref().map(|v| {
            let mut hash = blake3::Hasher::new();
            hash.update(b"kithrail/decisions/v1\0");
            hash.update(v.project.as_bytes());
            for id in v.knowledge.keys() {
                hash.update(&(id.len() as u64).to_le_bytes());
                hash.update(id.as_bytes());
            }
            hash.finalize().to_hex().to_string()
        });
        // Verify each signed comparison once per snapshot. The panels and
        // the local team picker must use the same evidence, even during sync.
        let (comparisons, model_holds) = if let Some(view) = &selected_view {
            let (summary, holds) = self.trial_summary(view, &settings, models)?;
            (Some(summary), holds)
        } else {
            (None, trials::ModelHolds::default())
        };
        let team = selected_view
            .as_ref()
            .zip(selected_policy.as_ref())
            .map(|(view, policy)| {
                self.team_selection(trials::team::Recommendation {
                    view,
                    policy,
                    holds: &model_holds,
                    settings: &settings,
                    health: &health,
                    links: &links,
                    fit: &fit,
                    history: &stats,
                    installed: &installed,
                    models,
                    compatible: guest_gaps.is_empty()
                        && (view.spec.architecture.is_empty()
                            || view.spec.architecture == health.arch),
                })
            })
            .transpose()?;
        let (missing, recommendations) = team.as_ref().map_or_else(
            || (trials::team::ROLES.to_vec(), vec![]),
            |selected| selected.gaps(&local_roles, models),
        );
        let task_guidance = match (selected_view.as_ref(), focus) {
            (Some(view), Some(id)) => crate::execute::steering::focused(&self.db, view, id)?,
            _ => None,
        };
        if let Some(v) = selected_view.as_mut() {
            let recent = self.messages(v, None, None)?;
            v.messages = recent.items;
            earlier_messages = recent.more;
            let notes = records::decisions(v, None)?;
            earlier_notes = notes.more;
            v.note_order = notes.items.iter().rev().map(|(id, _)| id.clone()).collect();
            v.knowledge = notes.items.into_iter().collect();
        }
        let publication = selected_view
            .as_ref()
            .zip(selected_policy.as_ref())
            .filter(|(v, _)| !v.spec.repos.is_empty())
            .map(|(v, p)| self.publication_info(v, p, &settings));
        let resumptions = selected_view
            .as_ref()
            .map(|v| goals::resumptions(v, &states, compact, focus))
            .unwrap_or_default();
        let confirmations = selected_view
            .as_ref()
            .and_then(|v| kithrail_sync::confirmations(&self.db, v).ok())
            .unwrap_or_default();
        let integrity = selected_view
            .as_ref()
            .and_then(|v| kithrail_sync::last_integrity(&self.db, v));
        let referenced_files = selected_view.as_ref().map_or(0, |v| Store::live(v).len());
        let maintenance = selected_view
            .as_ref()
            .zip(selected_policy.as_ref())
            .map(|(v, policy)| self.maintenance_snapshot(v, policy, &settings, &accounts))
            .transpose()?;
        // Check the snapshot and adopted revision before compacting them.
        // Withdrawing local access does not make the shared example editable.
        let sealed_example = if let Some(v) = selected_view.as_ref() {
            kithrail_project::example_basis(v)?.is_some()
        } else {
            false
        };
        let example_result = selected_view
            .as_ref()
            .filter(|_| sealed_example)
            .and_then(|v| v.publication_order.first())
            .cloned();
        let passed = if compact {
            selected_view
                .as_mut()
                .map(|v| compact_details(v, focus))
                .unwrap_or_default()
        } else {
            Map::new()
        };
        let intake = selected_view
            .as_ref()
            .map(|v| self.intake_status(v))
            .transpose()?;
        // Project history can contain many thousands of trial stamps and
        // reproduction records. The dashboard carries bounded summaries.
        if let Some(view) = selected_view.as_mut() {
            view.trials.clear();
            view.evaluation_panels.clear();
            view.reproductions.clear();
        }
        let model_usage = efficiency::report(
            &node,
            &model_usage,
            &stats,
            selected_view.as_ref().map(|v| &v.agents),
        );
        let mut dashboard = json!({
            "compact":compact,"focus":focus,"project_focus":project_focus,"passed_checks":passed,
            "publication":publication,"validation_queue":validation_queue,"review_queue":review_queue,"pending_evidence":pending_evidence,"version":1,"release":env!("CARGO_PKG_VERSION"),"revision":self.revision(),"time":now(),"device":self.db.identity().device(),"network":self.peer.is_some(),
            "custom_network":self.peer.as_ref().is_some_and(|p|p.custom_network()),
            "loopback_only":self.peer.as_ref().is_some_and(|p|p.loopback_only()),
            "health":health,"peers":peers,"links":links,"projects":projects,"view":selected_view,"spec_hash":selected_view.as_ref().map(|v|digest(&v.spec)),"policy":selected_policy,
            "model_usage":model_usage,"states":states,"active_attempts":active_attempts,"preferred_candidates":preferred_candidates,"gates":gates,"experience":stats,"metrics":measurements,
            "history":history,"earlier_messages":earlier_messages,"earlier_notes":earlier_notes,
            "decision_count":decision_count,"decision_digest":decision_digest,
            "decision_limits":decision_limits
        });
        dashboard["bids"] = json!(preview.offers);
        dashboard["retry_ready"] = json!(preview.retry_ready);
        dashboard["waiting"] = json!(waiting);
        dashboard["work_retries"] = json!(work_retries);
        dashboard["jobs"] = json!(jobs);
        dashboard["activity"] = json!(active);
        dashboard["rewards"] = self
            .dashboard_reward_status(selected_view.as_ref())
            .unwrap_or_else(|_| json!({"state":"unavailable"}));
        dashboard["machine"] = self.machine_status();
        dashboard["physical_limits"] = self.db.physical_limits()?;
        let power_hold = (dashboard["physical_limits"]["can_compute"] == false).then(|| {
            if dashboard["physical_limits"]["power_clock_hold"] == true {
                "Check the date. An electricity reservation is ahead of the clock"
            } else {
                "Daily electricity allowance exhausted"
            }
        });
        dashboard["farm"] = self.state.lock().farm.status();
        if let Some(v) = &selected_view {
            dashboard["lifecycle"] = self.lifecycle(v, &settings)?;
        }
        dashboard["task_guidance"] = task_guidance.unwrap_or(Value::Null);
        dashboard["idle_test_status"] = self.idle_test_status(limits.idle_benchmarks, now())?;
        dashboard["personal_providers"] = json!(["codex", "claude"]);
        dashboard["fit"] = json!(fit);
        dashboard["exploration"] = exploration_status;
        dashboard["local_team"] = json!(team);
        if let Some(summary) = comparisons {
            dashboard["model_trials"] = summary;
        }
        dashboard["intake"] = json!(intake);
        dashboard["maintenance"] = json!(maintenance);
        dashboard["volunteer"] = self.offer_status()?;
        dashboard["confirmations"] = json!(confirmations);
        dashboard["integrity"] = json!(integrity);
        dashboard["referenced_files"] = json!(referenced_files);
        dashboard["peer_work"] = json!(peer_work);
        dashboard["goal_status"] = json!(goal_status);
        dashboard["subscription_holds"] = json!(subscription_holds);
        dashboard["resumptions"] = json!(resumptions);
        if let Some(v) = &selected_view {
            let text_only: Vec<_> = goals::text_only_checks(&v.spec).collect();
            if !text_only.is_empty() {
                dashboard["text_only_checks"] = json!(text_only);
            }
            let affected = goals::cancelled_dependencies(
                v.tasks
                    .values()
                    .filter(|t| states.get(&t.id) != Some(&State::Superseded)),
            );
            if !affected.is_empty() {
                dashboard["cancelled_dependencies"] = json!(affected);
            }
        }
        let (installation, diagnostic_wait) = {
            let state = self.state.lock();
            let mib = resource_limits.guest.memory_mib;
            let wait = json!({
                "guest":state.diagnostic_wait(mib.min(512)),
                "graphics":state.diagnostic_wait(mib.min(1536)),
            });
            (state.installation.clone(), wait)
        };
        let cargo = selected_view
            .as_ref()
            .map(|v| self.cargo_status(&v.project))
            .transpose()?
            .flatten();
        let replicated_input = enrolled
            && selected_view
                .as_ref()
                .and_then(|v| settings.projects.get(&v.project))
                .is_some_and(|a| a.replicated_input);
        let suggested_objective = selected_view
            .as_ref()
            .filter(|v| v.objectives.is_empty())
            .and_then(|v| kithrail_project::suggested_objective(&v.spec));
        let example = replicated_input && sealed_example;
        dashboard["diagnostic_wait"] = diagnostic_wait;
        dashboard["replicated_input"] = json!(replicated_input);
        dashboard["example"] = json!(example);
        dashboard["sealed_example"] = json!(sealed_example);
        dashboard["example_result"] = json!(example_result);
        dashboard["suggested_objective"] = json!(suggested_objective);
        dashboard["relocation"] = json!(settings.relocation()?);
        let local = json!({
            "installation":installation,"cargo":cargo,"cargo_problem":cargo_problem,"package_bytes":self.db.package_usage()?,"local_backend":self.local_backend(),"catalog":models,"ollama":labels,"model_licenses":licenses,"installed":installed,"upgrade_backup":self.db.upgrade_backup()?,"restored_at":self.db.local::<u64>("restored-at")?,"accounts":accounts,"account_usage":account_usage,"bindings":bindings,"contribution":limits,"validation":validation,"assigned":selected_view.as_ref().is_some_and(|v|settings.projects.contains_key(&v.project)),"enrolled":enrolled,"shared_sources":shared_sources,"vm":vm,"disk_bytes":storage,"artifact_bytes":self.db.cache_usage()?,"cache_disk_allowance":self.db.cache_disk_allowance()?,"cache_mib":settings.max_cache_mib,"sync_mib":settings.max_sync_mib,
            "guest_tools":guest_tools,"guest_gaps":guest_gaps,"guest_issue":guest_issue,"host_limits":doctor::host_limits().ok().flatten(),"baseline":baseline,"baseline_key":baseline_key,"resource_limits":resource_limits,"limits_hash":settings.limits_hash(),"blocked":limits.blocked(&health,now(),true).or(power_hold),
            "automatic_guest_blocked":limits.automatic_guest_blocked(&health,now(),false).or(power_hold),"missing":missing,"recommendations":recommendations
        });
        let Value::Object(fields) = local else {
            unreachable!()
        };
        dashboard.as_object_mut().unwrap().extend(fields);
        if !reviewed_at.is_empty() {
            dashboard["fleet_review_times"] = json!(reviewed_at);
        }
        Ok(dashboard)
    }
    pub fn contribution(
        &self,
        config: Contribution,
        limits: Option<ResourceLimits>,
        expected: Option<Id>,
    ) -> Result<()> {
        config.check()?;
        let (mut settings, revision) = {
            let mut state = self.state.lock();
            ensure!(
                state.offer.is_none(),
                "end the temporary compute offer before changing limits"
            );
            ensure!(
                expected.is_none_or(|hash| hash == state.settings.limits_hash()),
                "this device’s limits changed. Reopen the form to review current settings"
            );
            let mut next = state.settings.clone();
            next.contribution.slots = config.slots;
            next.contribution.provider_slots = config.provider_slots;
            next.contribution.idle_benchmarks = config.idle_benchmarks;
            // Changing admission alone must not cancel paid calls, clear
            // retries or replace adapters. Drain excess jobs naturally.
            if next.contribution == config
                && limits
                    .as_ref()
                    .is_none_or(|l| digest(l) == digest(&next.limits()))
            {
                if next.contribution != state.settings.contribution {
                    self.db.set_local("settings", &next)?;
                    if config.idle_benchmarks < state.settings.contribution.idle_benchmarks {
                        for job in state.jobs.values().filter(|j| j.op.idle_benchmark()) {
                            job.token.cancel();
                        }
                    }
                    if config.idle_benchmarks != state.settings.contribution.idle_benchmarks {
                        state.retry.remove(benchmark::IDLE_SCAN);
                    }
                    state.configuration.cancel();
                    state.configuration = CancellationToken::new();
                    state.settings = next;
                    self.bump("");
                }
                return Ok(());
            }
            (next, state.configuration.child_token())
        };
        settings.contribution = config;
        if let Some(limits) = limits {
            settings.max_generations = limits.max_generations;
            settings.max_tokens = limits.max_tokens;
            settings.max_sync_mib = limits.max_sync_mib;
            settings.max_cache_mib = limits.max_cache_mib;
            if let Some(vm) = settings.vm.as_mut() {
                vm.limits = limits.guest.clone();
            }
            settings.guest_defaults = limits.guest;
        }
        self.apply_settings(settings, Some(&revision))
    }
}

#[derive(Serialize)]
struct HistoryRow {
    id: Id,
    author: Id,
    time: u64,
    epoch: u64,
    sequence: u64,
    summary: String,
    error: bool,
}
impl HistoryRow {
    // Interpret the signed action at that point in history. Later votes and
    // user-authored titles cannot turn a recorded failure into a success.
    fn failed(action: &Action) -> bool {
        match action {
            Action::Failed { .. }
            | Action::ReopenAfterCheck { .. }
            | Action::RejectRepeatedCorrection { .. }
            | Action::VisualAssessment { approve: false, .. } => true,
            Action::Validate { checks, .. } => checks.iter().any(|check| !check.passed),
            Action::Reproduce { observations, .. } => observations
                .iter()
                .any(|item| matches!(item.result, ObservationResult::Failed(_))),
            Action::Review {
                approve,
                blocking,
                reruns,
                ..
            } => !approve || *blocking || reruns.iter().any(|check| !check.passed),
            _ => false,
        }
    }

    fn from_event(v: &View, e: Event, id: Id) -> Option<Self> {
        if v.conflicts.contains_key(&id) {
            return None;
        }
        let task = |k: &String| {
            v.tasks
                .get(k)
                .map(|t| t.work.title.clone())
                .unwrap_or_default()
        };
        let candidate = |k: &String| {
            v.candidates
                .get(k)
                .map(|c| task(&c.task))
                .unwrap_or_default()
        };
        use Action::*;
        let error = Self::failed(&e.action);
        let mut summary = match e.action {
            Project { spec, .. } => format!("Project specification recorded · {}", spec.name),
            Snapshot { .. } => "Shared pinned project inputs".into(),
            Profile { agent } => format!("Recorded profile for {}", agent.profile.name),
            RetireAgent { agent } => format!("Retired {}", v.agents.get(&agent)?.profile.name),
            Objective {
                revision, title, ..
            }
            | Goal {
                revision, title, ..
            } => format!("Objective revision {revision} · {title}"),
            Continue { attempt, .. } => format!(
                "Draft ready to continue · {}",
                task(&v.attempts.get(&attempt)?.task)
            ),
            Intake { settings, .. } => {
                if settings.is_some() {
                    "Confirmed continuous work".into()
                } else {
                    "Stopped automatic intake".into()
                }
            }
            ImportIssue { issue, title, .. } => {
                format!("Queued {}#{} · {title}", issue.remote, issue.number)
            }
            DismissIntake {
                objective,
                revision,
            } => format!("Dismissed incoming request · {objective} revision {revision}"),
            FollowUp { candidate: k, .. } => format!("Queued review follow-up · {}", candidate(&k)),
            Opportunity { title, .. } => format!("Proposed maintenance · {title}"),
            MaintenanceWindow { terms: Some(t), .. } => format!(
                "Owner allowed up to {} more maintenance suggestions over {} hours",
                t.count, t.hours
            ),
            MaintenanceWindow { terms: None, .. } => {
                "Owner stopped extra maintenance suggestions".into()
            }
            Plan { tasks, .. } => format!(
                "Accepted a plan with {} {}",
                tasks.len(),
                if tasks.len() == 1 { "task" } else { "tasks" }
            ),
            Claim { task: k, .. } => format!("Reserved work · {}", task(&k)),
            Start { attempt } => format!("Started · {}", task(&v.attempts.get(&attempt)?.task)),
            Checkpoint { suspend: false, .. } => return None,
            Checkpoint { attempt, .. } => format!(
                "Saved checkpoint · {}",
                task(&v.attempts.get(&attempt)?.task)
            ),
            Failed { attempt, .. } => {
                format!("Attempt failed · {}", task(&v.attempts.get(&attempt)?.task))
            }
            Submit {
                attempt,
                rebased_from,
                ..
            } => format!(
                "{} · {}",
                if rebased_from.is_some() {
                    "Submitted on new base"
                } else {
                    "Candidate submitted"
                },
                task(&v.attempts.get(&attempt)?.task)
            ),
            Validate { candidate: k, .. } if error => {
                format!("Validation failed · {}", candidate(&k))
            }
            Validate { candidate: k, .. } => format!("Validation recorded · {}", candidate(&k)),
            Reproduce {
                candidate: k,
                observations,
            } => {
                let summary = if error {
                    "Independent rerun found a failed check"
                } else if observations.is_empty()
                    || observations
                        .iter()
                        .any(|item| item.result == ObservationResult::Inconclusive)
                {
                    "Independent rerun inconclusive"
                } else {
                    "Independent rerun passed"
                };
                format!("{summary} · {}", candidate(&k))
            }
            ChallengeFinding { .. } => "Finding challenged".into(),
            ModelTrial { change } => match change {
                TrialAction::Record { .. } => "Recorded model comparison",
                TrialAction::Withdraw { .. } => "Model report withdrawn",
                TrialAction::Request { .. } => "Independent model trials requested",
                TrialAction::Resolve { .. } => "Model warning reconsidered",
            }
            .into(),
            ResolveFinding { uphold, .. } => if uphold {
                "Finding upheld"
            } else {
                "Finding withdrawn"
            }
            .into(),
            Review { candidate: k, .. } if error => {
                format!("Changes requested · {}", candidate(&k))
            }
            Review { candidate: k, .. } => format!("Review recorded · {}", candidate(&k)),
            VisualAssessment {
                candidate: k,
                approve,
                ..
            } => format!(
                "Visual assessment · {} · {}",
                candidate(&k),
                if approve { "approved" } else { "rejected" }
            ),
            Permit { candidate: k } => format!("Owner approval · {}", candidate(&k)),
            Publication { stage, .. } => {
                format!("Publication update · {} #{}", stage.repo, stage.pr)
            }
            Adopt { candidate: k, .. } => format!("Verified external commit · {}", candidate(&k)),
            Accept { candidate: k, .. } => format!("Work accepted · {}", candidate(&k)),
            Reopen { task: k, .. } => format!("Reopened · {}", task(&k)),
            ReopenAfterCheck { task: k, .. } => format!("Required CI failed · {}", task(&k)),
            RejectRepeatedCorrection { candidate: k, .. } => {
                format!("Correction repeated failed files · {}", candidate(&k))
            }
            ConfirmClosed { candidate: k, .. } => {
                format!("Confirmed closed without merge · {}", candidate(&k))
            }
            Handoff { attempt, .. } => format!(
                "Requested help and saved work · {}",
                task(&v.attempts.get(&attempt)?.task)
            ),
            Mention {
                task: k, target, ..
            } => format!(
                "Asked {} for help · {}",
                v.agents.get(&target)?.profile.name,
                task(&k)
            ),
            Advice { .. } => "Answered a request for help".into(),
            Message {
                channel: Channel::Direct(_),
                ..
            } => return None,
            Message {
                channel: Channel::Assistance(k),
                ..
            } => format!("Help requested · {}", task(&k)),
            Message { .. } => "New discussion message".into(),
            Announcement { .. } => "Owner announcement".into(),
            OrganizationPause { paused } => if paused {
                "Organization paused"
            } else {
                "Organization resumed"
            }
            .into(),
            Knowledge { note } => format!("Decision recorded · {}", note.title),
            Pause { paused } => if paused {
                "Project paused"
            } else {
                "Project resumed"
            }
            .into(),
            Question { task: k, .. } => format!("Decision requested · {}", task(&k)),
            Answer { task: k, .. } => format!("Guidance received · {}", task(&k)),
            Cancel { task: k, .. } => format!("Cancelled · {}", task(&k)),
        };
        kithrail_project::truncate(&mut summary, 220);
        Some(Self {
            id,
            author: e.author,
            time: e.time,
            epoch: e.epoch,
            sequence: e.seq,
            summary,
            error,
        })
    }
}
