//! Local scheduling preferences. No signed project event, enrollment,
//! credential or other node's preferences change when focus changes.
use super::*;
use kithrail_scheduler::{
    DispatchRank,
    focus::{Demand, History, Mix, Mode, Policy, Turn},
};
use std::collections::BTreeSet;

const KEY: &str = "project-focus/v1";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Focus {
    pub policy: Policy,
    history: History,
}

/// Only a successful job start updates the explanation. Do not let a later
/// refresh or a rejected resource reservation take credit for that start.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Selection {
    at: u64,
    project: Id,
    kind: Priority,
    step: &'static str,
    waiting: usize,
    active: usize,
    project_share: f64,
    queue_share: f64,
}

#[derive(Default)]
pub(super) struct Coverage(Map<Map<Priority>>);
impl Coverage {
    pub fn observe(&mut self, v: &View, jobs: &Map<Job>, peers: &coordination::Activity, at: u64) {
        let covered = self.0.entry(v.project.clone()).or_default();
        // Advisory activity ranks below a winning signed lease or a local
        // job. Count each agent once, even during a handoff between steps.
        covered.extend(peers.agents.clone());
        // Claims can outlive a connection. Use the same winning lease,
        // expiry, revision and cancellation rules as the task board.
        for a in v
            .attempts
            .values()
            .filter(|a| a.until > at && !a.suspended && a.result.is_none() && a.failure.is_none())
        {
            if let Some(t) = v.tasks.get(&a.task)
                && v.active(&a.task, at)
                    .is_some_and(|winner| winner.id == a.id)
                && matches!(v.state(t, at), State::Running | State::Claimed)
            {
                covered.insert(a.agent.clone(), t.priority);
            }
        }
        for j in jobs.values().filter(|j| j.project == v.project) {
            let Some(agent) = &j.agent else { continue };
            let kind = match &j.op {
                Operation::Plan { objective, .. } => {
                    v.objectives.get(objective).map(|o| o.priority)
                }
                Operation::Discover { .. } => Some(Priority::Improvement),
                _ => j
                    .task
                    .as_ref()
                    .and_then(|id| v.tasks.get(id))
                    .map(|t| t.priority),
            };
            if let Some(kind) = kind {
                covered.insert(agent.clone(), kind);
            }
        }
    }
    fn demand(&self, project: &str) -> Demand {
        let mut d = Demand::default();
        if let Some(agents) = self.0.get(project) {
            for kind in agents.values() {
                d.cover(*kind);
            }
        }
        d
    }
    pub fn started(&mut self, job: &Job, kind: Priority) {
        if let Some(id) = &job.agent {
            self.0
                .entry(job.project.clone())
                .or_default()
                .insert(id.clone(), kind);
        }
    }
}

pub(super) struct Pick {
    pub index: usize,
    allocation: Option<(Turn, Selection)>,
}

impl Focus {
    pub fn load(db: &Store) -> Result<Self> {
        let saved: Self = db.local(KEY)?.unwrap_or_default();
        saved.policy.mix.validate()?;
        // A removed or expired project must never silently widen a restriction.
        saved.policy.projects.validate(|_| true)?;
        Ok(saved)
    }

    /// Input is in ordinary rank order with unavailable jobs removed.
    pub fn select(
        &self,
        node: &str,
        at: u64,
        coverage: &Coverage,
        jobs: &[(DispatchRank, Job)],
    ) -> Option<Pick> {
        let best = jobs.first()?.0;
        if best.queue().is_none() {
            return Some(Pick {
                index: 0,
                allocation: None,
            });
        }
        let mut work = Map::new();
        let mut seen = BTreeSet::new();
        let mut first = std::collections::BTreeMap::new();
        for (index, (rank, job)) in jobs.iter().enumerate() {
            // Optional idle inspection cannot displace real work.
            if (*rank == DispatchRank::Discover) != (best == DispatchRank::Discover) {
                continue;
            }
            let Some((kind, created)) = rank.queue() else {
                continue;
            };
            let key = match &job.op {
                Operation::Plan { objective, .. } => (0, objective.as_str()),
                _ => (1, job.task.as_deref().unwrap_or(&job.key)),
            };
            if !seen.insert((&job.project, key)) {
                continue;
            }
            first.entry((&job.project, kind)).or_insert(index);
            work.entry(job.project.clone())
                .or_insert_with(|| coverage.demand(&job.project))
                .add(&self.policy.mix, kind, at.saturating_sub(created));
        }
        let turn = self.policy.allocate(node, &self.history, &mut work)?;
        let index = first[&(&turn.project, turn.kind)];
        let demand = &work[&turn.project];
        let queue = &demand.queues[&turn.kind];
        let selection = Selection {
            at,
            project: turn.project.clone(),
            kind: turn.kind,
            step: jobs[index].1.label(),
            waiting: queue.waiting,
            active: queue.active,
            project_share: demand.share,
            queue_share: queue.share,
        };
        Some(Pick {
            index,
            allocation: Some((turn, selection)),
        })
    }
}

impl Inner {
    /// The caller has reserved the job and holds the dispatch lock. A
    /// failed save leaves the old balances intact and the job unstarted.
    pub(super) fn record_pick(&mut self, db: &Store, pick: Pick) -> Result<()> {
        if let Some((turn, selection)) = pick.allocation {
            if turn.history != self.focus.history {
                let updated = Focus {
                    policy: self.focus.policy.clone(),
                    history: turn.history,
                };
                db.set_local(KEY, &updated)?;
                self.focus = updated;
            }
            self.last_focus = Some(selection);
        }
        Ok(())
    }
}

pub(super) fn skipped(
    settings: &Settings,
    view: &View,
    grant: &Grant,
    pending: usize,
) -> Option<&'static str> {
    if view.paused {
        Some("Project paused")
    } else if pending > 0 {
        Some("Waiting for sync")
    } else if !grant.can_execute() {
        Some("No execution grant")
    } else if !settings
        .projects
        .get(&view.project)
        .is_some_and(|a| a.covers(view))
    {
        Some("Review project access")
    } else {
        None
    }
}

impl Runtime {
    /// A draft changes no credits or authority. Reuse the live board's
    /// projection without rebuilding the full dashboard on each keystroke.
    pub(super) fn project_focus(&self, preview: Option<Policy>) -> Result<Value> {
        let (mut focus, last, jobs, settings, links) = {
            let inner = self.state.lock();
            (
                inner.focus.clone(),
                inner.last_focus.clone(),
                inner.jobs.clone(),
                inner.settings.clone(),
                inner.links.clone(),
            )
        };
        let expected = focus.policy.revision();
        let draft = preview.is_some();
        if let Some(policy) = preview {
            policy.mix.validate()?;
            focus = Focus {
                policy,
                history: History::default(),
            };
        }
        let node = self.db.identity().id();
        let at = now();
        let mut projection = Preview::default();
        for id in self.db.projects()? {
            let charter = self.db.charter(&id)?;
            let Ok(grant) = charter.current().grant(&node, at) else {
                continue;
            };
            let view = self.db.view(&id)?;
            let reason = skipped(&settings, &view, grant, self.db.pending(&id)?).or_else(|| {
                workflow::setup::Hold::active(&self.db, &id, &settings.projects[&id], at)
                    .map(workflow::setup::Hold::message)
            });
            let policy = charter.current();
            let peers = coordination::Peers::read(&links, &view, policy).activity(&view, policy);
            projection.observe(&view, &focus.policy, &jobs, &peers, at, reason);
        }
        if draft {
            focus
                .policy
                .projects
                .validate(|id| projection.names.contains_key(id))?;
        }
        let mut result = projection.report(&node, focus, last);
        result["expected"] = json!(expected);
        Ok(result)
    }
    pub(super) fn set_focus(&self, expected: Id, mut policy: Policy) -> Result<Value> {
        policy.mix.validate()?;
        let node = self.db.identity().id();
        let mut known = BTreeSet::new();
        for id in self.db.projects()? {
            if self.db.charter(&id)?.current().grant(&node, now()).is_ok() {
                known.insert(id);
            }
        }
        policy.projects.validate(|id| known.contains(id))?;
        if let Mode::Weighted { shares } = &mut policy.projects {
            shares.retain(|_, w| *w > 0);
        }
        let mut state = self.state.lock();
        ensure!(
            state.focus.policy.revision() == expected,
            "Focus changed on this computer. Reopen Project focus and review the new values."
        );
        if state.focus.policy != policy {
            let focus = Focus {
                policy: policy.clone(),
                history: History::default(),
            };
            self.db.set_local(KEY, &focus)?;
            state.focus = focus;
            state.interrupt_trial(None);
            state.retry.remove(benchmark::IDLE_SCAN);
            for job in state.jobs.values().filter(|j| {
                j.op.idle_benchmark() && !state.focus.policy.projects.includes(&j.project)
            }) {
                job.token.cancel();
            }
            state.last_focus = None;
            drop(state);
            self.bump("");
        }
        Ok(json!({"policy":policy,"expected":policy.revision()}))
    }
}

/// A live queue estimate is useful even while a computer is resting.
/// The last start above records the actual shares *after* worker checks.
#[derive(Default)]
pub(super) struct Preview {
    demand: Map<Demand>,
    skipped: Map<&'static str>,
    names: Map<String>,
}

impl Preview {
    pub fn observe(
        &mut self,
        view: &View,
        policy: &Policy,
        jobs: &Map<Job>,
        peers: &coordination::Activity,
        at: u64,
        reason: Option<&'static str>,
    ) {
        let mut coverage = Coverage::default();
        coverage.observe(view, jobs, peers, at);
        let id = &view.project;
        let mut d = coverage.demand(id);
        let mut busy = BTreeSet::new();
        let mut planning = peers.planning.iter().collect::<BTreeSet<_>>();
        for job in jobs.values().filter(|j| &j.project == id) {
            if let Some(task) = &job.task {
                busy.insert(task);
            }
            if let Operation::Plan { objective, .. } = &job.op {
                planning.insert(objective);
            }
        }
        for o in view
            .objectives
            .values()
            .filter(|o| !planning.contains(&o.id) && goals::can_plan(view, o))
        {
            d.add(&policy.mix, o.priority, at.saturating_sub(o.created));
        }
        let can_edit = !view.spec.read_only_checkout();
        for t in view.tasks.values().filter(|t| !busy.contains(&t.id)) {
            let ready = match view.state(t, at) {
                State::Ready | State::Reopened | State::Suspended | State::Rejected => {
                    can_edit && view.attempts_used(t) < ROUND_LIMIT
                }
                // One reviewer leaves a routine second seat open. A second
                // candidate on the same task can also need independent work.
                State::Review | State::Validation if !peers.occupied.is_empty() => {
                    view.candidates.values().any(|c| {
                        c.task == t.id
                            && c.round == t.round
                            && !peers.occupied.contains(&c.id)
                            && matches!(
                                c.gate(view.epoch, &view.spec),
                                Gate::Review | Gate::Visual | Gate::Permission | Gate::Tests
                            )
                    })
                }
                State::Review | State::Validation | State::Integration => true,
                _ => false,
            };
            if ready && let Some(o) = view.objectives.get(&t.objective) {
                d.add(&policy.mix, o.priority, at.saturating_sub(o.created));
            }
        }
        if let Some(s) = reason {
            self.skipped.insert(id.clone(), s);
        }
        self.names.insert(id.clone(), view.spec.name.clone());
        self.demand.insert(id.clone(), d);
    }

    pub fn report(mut self, node: &str, focus: Focus, last: Option<Selection>) -> Value {
        let expected = focus.policy.revision();
        let mut policy = focus.policy;
        // Do not return stale project IDs following a revocation.
        match &mut policy.projects {
            Mode::Full { project } if !self.names.contains_key(project) => project.clear(),
            Mode::Weighted { shares } => shares.retain(|id, _| self.names.contains_key(id)),
            _ => {}
        }
        let excluded = self
            .skipped
            .keys()
            .filter_map(|id| self.demand.remove(id).map(|d| (id.clone(), d)))
            .collect::<Map<_>>();
        policy.allocate(node, &focus.history, &mut self.demand);
        self.demand.extend(excluded);
        let last = last.filter(|s| self.names.contains_key(&s.project));
        json!({"expected":expected,"policy":policy,"defaults":Mix::default(),
            "projects":self.names,"queues":self.demand,"skipped":self.skipped,"last":last})
    }
}
