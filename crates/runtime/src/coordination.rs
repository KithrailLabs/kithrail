//! Advisory slots and transient progress for signed implementation claims.
//! Every peer chooses locally. A partition can still produce duplicate work.
//! A hint can only defer an otherwise eligible job for a bounded time.
use super::*;
use kithrail_sync::{ActivityHint, WorkNotice};
use std::{cmp::Reverse, collections::BTreeSet, time::Instant};

const FRESH: Duration = Duration::from_secs(35);
const MAX_HOLD: Duration = Duration::from_secs(1800);

#[derive(Clone, Debug, Default)]
pub(super) struct Offers {
    observed: Option<Instant>,
    pending: Vec<ActivityHint>,
    first_seen: Map<Instant>,
}

impl Offers {
    pub fn update(&mut self, at: Instant, pending: Vec<ActivityHint>) -> bool {
        // Two concurrent pulls may finish in the opposite order.
        if self.observed.is_some_and(|last| last > at) {
            return false;
        }
        let changed = self.pending != pending;
        self.first_seen
            .retain(|step, _| pending.iter().any(|h| h.step == *step));
        for hint in &pending {
            self.first_seen.entry(hint.step.clone()).or_insert(at);
        }
        self.pending = pending;
        self.observed = Some(at);
        changed
    }
    fn current(&self) -> impl Iterator<Item = &ActivityHint> {
        self.pending.iter().filter(|h| {
            self.observed.is_some_and(|s| s.elapsed() < FRESH)
                && self
                    .first_seen
                    .get(&h.step)
                    .is_some_and(|s| s.elapsed() < MAX_HOLD)
        })
    }
}

pub(super) struct Peers(Vec<(Id, ActivityHint)>);

/// An observation, never a controllable local job. Omit message IDs, task
/// text, published hashes, reservations and private provider information.
#[derive(Serialize)]
pub(super) struct PeerWork {
    node: Id,
    agent: Option<Id>,
    label: &'static str,
    task: Option<Id>,
    objective: Option<Id>,
    // Matched to this device's authorized view, never an ID supplied by the peer.
    #[serde(skip_serializing_if = "Option::is_none")]
    candidate: Option<Id>,
}

/// One snapshot for both the workforce display and the local focus estimate.
/// Nothing here is a claim, a grant, a reviewer vote or a persisted balance.
#[derive(Default)]
pub(super) struct Activity {
    pub reports: Vec<PeerWork>,
    pub agents: Map<Priority>,
    pub planning: BTreeSet<Id>,
    pub occupied: BTreeSet<Id>,
}

impl Peers {
    pub fn read(links: &Map<Link>, v: &View, p: &Policy) -> Self {
        let mut current = Vec::new();
        for link in links
            .values()
            .filter(|link| link.project == v.project && link.online)
        {
            if let Some(g) = p
                .grants
                .values()
                .find(|g| g.device.endpoint == link.endpoint && g.active(now()) && g.can_execute())
            {
                current.extend(
                    link.offers
                        .current()
                        .map(|h| (g.device.id.clone(), h.clone())),
                );
            }
        }
        Self(current)
    }

    /// Reconstruct the visible label and priority locally. The reporting node
    /// cannot choose its own weight or disclose a private assistance target.
    pub fn activity(&self, v: &View, p: &Policy) -> Activity {
        let mut activity = Activity::default();
        if v.paused || v.epoch != p.epoch || !self.0.iter().any(|(_, h)| h.started) {
            return activity;
        }
        let spec = digest(&v.spec);
        let mut show = |op: Operation,
                        task: Option<&Id>,
                        objective: Option<&Id>,
                        kind: Option<Priority>| {
            let step = key(v, &spec, &op);
            let mut occupied = BTreeSet::new();
            for (node, hint) in &self.0 {
                if !hint.started || hint.step != step {
                    continue;
                }
                if let Some(task) = task
                    && matches!(
                        v.state(&v.tasks[task], now()),
                        State::Blocked | State::Superseded | State::Cancelled | State::Completed
                    )
                {
                    continue;
                }
                let Some(slot) = seat(v, p, &op, node, hint) else {
                    continue;
                };
                activity.reports.push(PeerWork {
                    node: node.clone(),
                    agent: hint.agent.clone(),
                    label: op.label(),
                    task: task.cloned(),
                    objective: objective.cloned(),
                    candidate: match &op {
                        Operation::Validate { candidate }
                        | Operation::Review { candidate }
                        | Operation::Reproduce { candidate } => Some(candidate.clone()),
                        _ => None,
                    },
                });
                // An authorized collaborator can show what they are doing.
                // Only trusted executors influence allocation between projects.
                // Bound simultaneous reports by the same independent seats as
                // dispatch, even when multiple devices report one operator.
                if !p.grants.get(node).is_some_and(|g| g.trusted) {
                    continue;
                }
                let limit = capacity(v, &op).unwrap_or_default();
                if occupied.len() >= limit || !occupied.insert(slot.identity) {
                    continue;
                }
                if let (Some(agent), Some(kind)) = (&hint.agent, kind) {
                    activity.agents.entry(agent.clone()).or_insert(kind);
                }
                if occupied.len() == limit {
                    match &op {
                        Operation::Plan { objective, .. } => {
                            activity.planning.insert(objective.clone());
                        }
                        Operation::Review { candidate } | Operation::Validate { candidate } => {
                            activity.occupied.insert(candidate.clone());
                        }
                        _ => {}
                    }
                }
            }
        };
        for o in v.objectives.values().filter(|o| goals::can_plan(v, o)) {
            show(
                Operation::Plan {
                    objective: o.id.clone(),
                    revision: o.revision,
                },
                None,
                Some(&o.id),
                Some(o.priority),
            );
        }
        for c in v.candidates.values() {
            let Some(task) = v.tasks.get(&c.task) else {
                continue;
            };
            if task.round != c.round {
                continue;
            }
            let op = match c.gate(v.epoch, &v.spec) {
                Gate::Review => Operation::Review {
                    candidate: c.id.clone(),
                },
                Gate::Tests => Operation::Validate {
                    candidate: c.id.clone(),
                },
                _ if v.needs_witness(c) => Operation::Reproduce {
                    candidate: c.id.clone(),
                },
                _ => continue,
            };
            show(op, Some(&c.task), None, Some(task.priority));
        }
        for m in v.unanswered() {
            let Channel::Assistance(task) = &m.channel else {
                continue;
            };
            let Some(t) = v.tasks.get(task) else { continue };
            if matches!(v.state(t, now()), State::Blocked) {
                continue;
            }
            show(
                Operation::Assist {
                    message: m.id.clone(),
                },
                None,
                None,
                Some(t.priority),
            );
        }
        if let Some(basis) = v.maintenance_basis(now()) {
            show(
                Operation::Discover { basis },
                None,
                None,
                Some(Priority::Improvement),
            );
        }
        // A signed Start remains useful history after a peer goes away. A
        // matching live hint is also required before counting it as working.
        // These reports never change bidding, leases or reviewer eligibility.
        let at = now();
        for a in v.attempts.values().filter(|a| {
            a.started && a.until > at && !a.suspended && a.failure.is_none() && a.result.is_none()
        }) {
            let Some(agent) = v.agents.get(&a.agent) else {
                continue;
            };
            if !self.0.iter().any(|(node, h)| {
                h.started && h.agent.as_ref() == Some(&a.agent) && *node == agent.node
            }) {
                continue;
            }
            let Some(task) = v.tasks.get(&a.task) else {
                continue;
            };
            if v.retired_agents.contains_key(&a.agent)
                || v.active(&a.task, at).is_none_or(|winner| winner.id != a.id)
                || v.state(task, at) != State::Running
                || p.execution_grant(&agent.node, at).is_err()
            {
                continue;
            }
            let op = Operation::Implement {
                attempt: a.id.clone(),
                score: a.score,
            };
            let step = key(v, &spec, &op);
            if self.0.iter().any(|(node, h)| {
                h.started
                    && h.step == step
                    && h.agent.as_ref() == Some(&a.agent)
                    && *node == agent.node
            }) {
                activity.reports.push(PeerWork {
                    node: agent.node.clone(),
                    agent: Some(a.agent.clone()),
                    label: op.label(),
                    task: Some(a.task.clone()),
                    objective: None,
                    candidate: None,
                });
            }
        }
        activity
    }

    pub fn available(&self, v: &View, p: &Policy, spec: &str, op: &Operation) -> usize {
        let Some(limit) = capacity(v, op) else {
            return usize::MAX;
        };
        if self.0.is_empty() || limit == 0 {
            return limit;
        }
        let step = key(v, spec, op);
        let occupied = self
            .0
            .iter()
            .filter(|(_, hint)| hint.started && hint.step == step)
            .filter_map(|(node, hint)| seat(v, p, op, node, hint))
            .map(|seat| seat.identity)
            .collect::<BTreeSet<_>>();
        limit.saturating_sub(occupied.len())
    }
}

fn key(v: &View, spec: &str, op: &Operation) -> Id {
    digest(&("activity/v1", &v.project, v.epoch, spec, op))
}

fn capacity(v: &View, op: &Operation) -> Option<usize> {
    match op {
        Operation::Plan {
            objective,
            revision,
        } => Some(usize::from(
            v.objectives
                .get(objective)
                .is_some_and(|o| o.revision == *revision && v.needs_plan(o)),
        )),
        Operation::Review { candidate } => Some(
            v.candidates
                .get(candidate)
                .filter(|c| c.gate(v.epoch, &v.spec) == Gate::Review)
                .map_or(0, Candidate::reviews_needed),
        ),
        Operation::Validate { candidate } => Some(usize::from(
            v.candidates
                .get(candidate)
                .is_some_and(|c| c.gate(v.epoch, &v.spec) == Gate::Tests),
        )),
        Operation::Reproduce { candidate } => Some(usize::from(
            v.candidates
                .get(candidate)
                .is_some_and(|c| v.needs_witness(c)),
        )),
        Operation::Assist { .. } | Operation::Discover { .. } => Some(1),
        _ => None,
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Seat {
    waiting: bool,
    merit: Reverse<u32>,
    tiebreak: Id,
    identity: Id,
}

fn order_offers(offers: &mut [Seat], validation: &Map<u32>) {
    if validation.is_empty() {
        offers.sort_unstable();
        return;
    }
    offers.sort_unstable_by(|a, b| {
        let rank = |s: &Seat| {
            (
                s.waiting,
                Reverse(validation.get(&s.identity).copied().unwrap_or_default()),
            )
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
}

fn seat(v: &View, p: &Policy, op: &Operation, node: &str, hint: &ActivityHint) -> Option<Seat> {
    let g = p.execution_grant(node, now()).ok()?;
    if matches!(op, Operation::Assist { .. } | Operation::Implement { .. })
        && !p.author_identified(node)
    {
        return None;
    }
    if let Operation::Validate { candidate } | Operation::Review { candidate } = op
        && !v.candidates.get(candidate)?.independent(p, &v.agents, node)
    {
        return None;
    }
    let mut weight = 0;
    let identity = match op {
        Operation::Reproduce { candidate } => {
            let c = v.candidates.get(candidate)?;
            if !g.trusted
                || hint.agent.is_some()
                || !v.needs_witness(c)
                || !c.independent_witness(p, &v.agents, node)
            {
                return None;
            }
            node.to_owned()
        }
        Operation::Validate { candidate } => {
            if !g.trusted
                || hint.agent.is_some()
                || !v
                    .candidates
                    .get(candidate)?
                    .allows_validation_on(&v.agents, node)
            {
                return None;
            }
            node.to_owned()
        }
        _ => {
            let id = hint.agent.as_ref()?;
            let agent = v.agents.get(id)?;
            if agent.node != node
                || v.retired_agents.contains_key(id)
                || !v.spec.allowed_providers.contains(&agent.provider)
                || v.spec.check_agent_license(agent).is_err()
            {
                return None;
            }
            let skills = &agent.capabilities;
            match op {
                Operation::Review { candidate } => {
                    let c = v.candidates.get(candidate)?;
                    if !g.trusted || !kithrail_scheduler::can_review(c, agent) {
                        return None;
                    }
                    weight = c.weights.get(id).copied().unwrap_or(1000);
                    if v.spec.checks.iter().any(|c| c.visual) && agent.visual_review() {
                        weight += 1000;
                    }
                }
                Operation::Plan { .. }
                    if skills.contains("plan") || skills.contains("classify") =>
                {
                    weight = u32::from(skills.contains("plan"));
                }
                Operation::Assist { message } if skills.contains("assist") => {
                    let m = v.messages.iter().find(|m| m.id == *message)?;
                    if m.agent.as_ref() == Some(id) || m.target.as_ref().is_some_and(|t| t != id) {
                        return None;
                    }
                }
                Operation::Discover { .. } if skills.contains("discover") => {}
                _ => return None,
            }
            id.clone()
        }
    };
    let tiebreak = digest(&(&hint.step, &identity));
    let identity = if matches!(op, Operation::Review { .. }) {
        p.public_reviews
            .as_ref()
            .and_then(|r| r.operators.get(node))
            .cloned()
            .unwrap_or(identity)
    } else {
        identity
    };
    Some(Seat {
        waiting: !hint.started,
        merit: Reverse(weight),
        tiebreak,
        identity,
    })
}

struct Notice<'a> {
    runtime: &'a Runtime,
    project: Id,
    token: Option<WorkNotice>,
}

impl Drop for Notice<'_> {
    fn drop(&mut self) {
        drop(self.token.take());
        self.runtime.bump(&self.project);
    }
}

impl Runtime {
    // Implementation arbitration has already concluded. Do not run
    // coordination again or let an unavailable notice block useful work.
    pub(super) fn report_implementation(&self, job: &Job, v: &View) -> Option<impl Drop + '_> {
        let peer = self.peer.as_ref()?;
        let token = peer.offer_work(
            &job.project,
            ActivityHint {
                step: key(v, &job.spec, &job.op),
                agent: job.agent.clone(),
                started: true,
            },
        )?;
        self.bump(&job.project);
        Some(Notice {
            runtime: self,
            project: job.project.clone(),
            token: Some(token),
        })
    }

    pub(super) async fn coordinate(&self, job: &Job, v: &View) -> Result<Option<impl Drop + '_>> {
        let Some(peer) = &self.peer else {
            return Ok(None);
        };
        let Some(limit) = capacity(v, &job.op) else {
            return Ok(None);
        };
        let node = self.db.identity().id();
        let charter = self.db.charter(&job.project)?;
        let policy = charter.current();
        if !policy
            .grants
            .values()
            .any(|g| g.device.id != node && g.active(now()) && g.can_execute())
        {
            return Ok(None);
        }
        let step = key(v, &job.spec, &job.op);
        let hint = ActivityHint {
            step: step.clone(),
            agent: job.agent.clone(),
            started: false,
        };
        let Some(token) = peer.offer_work(&job.project, hint.clone()) else {
            return Ok(None);
        };
        let notice = Notice {
            runtime: self,
            project: job.project.clone(),
            token: Some(token),
        };
        self.bump(&job.project);
        // Announcements cause ordinary authenticated pulls. A missing peer or
        // a dropped hint never becomes a consensus requirement.
        tokio::select! {
            _=job.token.cancelled()=>bail!("job cancelled during coordination"),
            _=tokio::time::sleep(Duration::from_millis(1800))=>{}
        }
        let current = self.db.view(&job.project)?;
        self.permitted(job, &current)?;
        let slots = capacity(&current, &job.op).unwrap_or(0).min(limit);
        let mut peers = Peers::read(&self.state.lock().links, &current, policy);
        peers.0.extend(
            peer.local_work(&job.project)
                .into_iter()
                .map(|h| (node.clone(), h)),
        );
        let mut offered = peers
            .0
            .iter()
            .filter(|(_, h)| h.step == step)
            .filter_map(|(n, h)| seat(&current, policy, &job.op, n, h))
            .collect::<Vec<_>>();
        let preferences = if offered.len() > 1
            && let Operation::Validate { candidate } = &job.op
            && let Some(c) = current.candidates.get(candidate)
        {
            // Only break ties between actual offers. No extra wait for an
            // offline validator. A peer already checking still wins.
            kithrail_scheduler::validation_preferences(&current, policy, c, now())
        } else {
            Map::new()
        };
        order_offers(&mut offered, &preferences);
        let mut distinct = BTreeSet::new();
        let own = seat(&current, policy, &job.op, &node, &hint);
        let chosen = offered
            .iter()
            .filter(|s| distinct.insert(s.identity.as_str()))
            .take(slots)
            .any(|s| own.as_ref() == Some(s));
        if !chosen {
            // Defer locally and immediately release the slot. No inference,
            // evidence, signed vote or allowance reservation was created.
            self.state.lock().retry.insert(job.key.clone(), now() + 3);
            job.token.cancel();
            return Ok(None);
        }
        notice.token.as_ref().unwrap().start();
        self.bump(&job.project);
        Ok(Some(notice))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[test]
    fn a_validation_offer_spares_reviewers_without_preempting_work_or_waiting_for_a_peer() {
        let offer = |node: &str, waiting| Seat {
            waiting,
            merit: Reverse(0),
            tiebreak: node.into(),
            identity: node.into(),
        };
        let rank = Map::from([("first".into(), 1), ("spare".into(), 2)]);
        let mut at_rest = [offer("first", true), offer("spare", true)];
        order_offers(&mut at_rest, &rank);
        assert_eq!(at_rest[0].identity, "spare");
        order_offers(&mut at_rest, &Map::new());
        assert_eq!(at_rest[0].identity, "first");
        let mut active = [offer("spare", true), offer("first", false)];
        order_offers(&mut active, &rank);
        assert_eq!(active[0].identity, "first");
        let mut alone = [offer("first", true)];
        order_offers(&mut alone, &rank);
        assert_eq!(alone[0].identity, "first");
    }

    #[test]
    fn expire_hints_on_local_time_and_ignore_out_of_order_pulls() {
        let mut offers = Offers::default();
        let h = ActivityHint {
            step: digest(&"test"),
            agent: None,
            started: true,
        };
        let t = Instant::now();
        assert!(offers.update(t - FRESH, vec![h.clone()]));
        assert_eq!(offers.current().count(), 0);
        assert!(!offers.update(t, vec![h.clone()]));
        assert!(!offers.update(t - Duration::from_secs(1), vec![]));
        assert_eq!(offers.current().count(), 1);
        offers.first_seen.insert(h.step, t - MAX_HOLD);
        assert_eq!(offers.current().count(), 0);
        assert!(offers.update(t, vec![]));
        assert!(offers.first_seen.is_empty());
    }

    fn add(rt: &Runtime, project: &str, skill: &str) -> Result<Id> {
        let a = Agent {
            generation: None,
            provider: "local".into(),
            node: rt.db.identity().id(),
            model: "planner".into(),
            weight_license: None,
            family: "test".into(),
            context: 8192,
            capabilities: [skill.into()].into(),
            profile: Profile {
                personality: None,
                name: "Fixture Worker".into(),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
        };
        let identity = a.id();
        rt.db.append(project, Action::Profile { agent: a })?;
        let spec = rt.db.view(project)?.spec;
        let mut inner = rt.state.lock();
        inner
            .settings
            .projects
            .insert(project.into(), Assignment::new(spec));
        let rules = &mut inner.settings.contribution;
        rules.enabled = true;
        rules.idle_seconds = 0;
        rules.max_cpu_percent = 100;
        rules.min_free_mib = 0;
        inner.health = Health {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            cores: 4,
            total_mib: 16000,
            free_mib: 10000,
            on_ac: Some(true),
            ..Default::default()
        };
        Ok(identity)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    #[ignore = "requires loopback QUIC"]
    async fn simultaneous_planners_yield_without_creating_authority_or_blocking_other_work()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut machines = Vec::new();
        for name in ["one", "two"] {
            let home = temp.path().join(name);
            std::fs::create_dir(&home)?;
            let db = Store::open(home.join("state.db"), Identity::generate())?;
            let peer = Peer::loopback(db.clone(), 0).await?;
            machines.push(Runtime::new(db, home, Some(peer))?);
        }
        let (owner, worker) = (&machines[0], &machines[1]);
        let p = owner
            .db
            .create(ProjectSpec::observe("Sample", "Operate an orchard"))?;
        let ticket = owner.db.invite(
            &p,
            Grant {
                device: worker.db.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            600,
        )?;
        worker.db.join(&owner.db.identity().id(), &ticket)?;
        let (a, b) = (owner.peer.as_ref().unwrap(), worker.peer.as_ref().unwrap());
        let (ea, eb) = (a.address(&p), b.address(&p));
        b.pair(&ea)?;
        a.pair(&eb)?;
        for id in ["first", "second"] {
            owner.db.append(
                &p,
                Action::Objective {
                    id: id.into(),
                    title: format!("Improve {id} harvest"),
                    revision: 1,
                    priority: Priority::Directed,
                },
            )?;
        }
        let ida = add(owner, &p, "plan")?;
        worker.sync_one(&ea).await?;
        let idb = add(worker, &p, "classify")?;
        owner.sync_one(&eb).await?;
        let v = owner.db.view(&p)?;
        let policy = owner.db.charter(&p)?;
        let policy = policy.current();
        let spec = digest(&v.spec);
        let op = |objective: &str| Operation::Plan {
            objective: objective.into(),
            revision: 1,
        };
        let plan = op("first");
        let job = |agent: Id| Job {
            project: p.clone(),
            key: id(),
            agent: Some(agent),
            spec: spec.clone(),
            epoch: v.epoch,
            task: None,
            op: plan.clone(),
            start: now(),
            provider: None,
            token: CancellationToken::new(),
        };
        let (left, right) = (job(ida.clone()), job(idb));
        let slots = |op: &Operation| {
            Peers::read(&worker.state.lock().links, &v, policy).available(&v, policy, &spec, op)
        };
        let pull = async {
            tokio::time::timeout(Duration::from_secs(1), async {
                while a.local_work(&p).is_empty() || b.local_work(&p).is_empty() {
                    tokio::task::yield_now().await;
                }
            })
            .await?;
            tokio::try_join!(owner.sync_one(&eb), worker.sync_one(&ea))?;
            assert_eq!(slots(&plan), 1, "unconfirmed offers do not reserve slots");
            assert_eq!(worker.dashboard(Some(&p))?["peer_work"], json!([]));
            Ok::<_, anyhow::Error>(())
        };
        let (first, second, ()) = tokio::try_join!(
            owner.coordinate(&left, &v),
            worker.coordinate(&right, &v),
            pull
        )?;
        assert!(first.is_some() && second.is_none() && right.token.is_cancelled());
        worker.sync_one(&ea).await?;
        assert_eq!(slots(&plan), 0);
        let reports = worker.dashboard(Some(&p))?["peer_work"].clone();
        assert_eq!(
            reports,
            json!([{
                "node":owner.db.identity().id(),"agent":left.agent,"label":"Planning",
                "objective":"first","task":null
            }])
        );
        assert_eq!(slots(&op("second")), 1);
        assert!(!worker.db.view(&p)?.objectives["first"].planned);
        let mut links = worker.state.lock().links.clone();
        links.values_mut().for_each(|l| l.online = false);
        assert_eq!(
            Peers::read(&links, &v, policy).available(&v, policy, &spec, &plan),
            1
        );
        let mut revoked = policy.clone();
        revoked.grants.remove(&owner.db.identity().id());
        assert_eq!(
            Peers::read(&worker.state.lock().links, &v, &revoked)
                .available(&v, &revoked, &spec, &plan),
            1
        );
        assert!(
            Peers::read(&links, &v, policy)
                .activity(&v, policy)
                .reports
                .is_empty()
        );
        let mut next = v.clone();
        next.epoch += 1;
        assert!(
            Peers::read(&worker.state.lock().links, &next, policy)
                .activity(&next, policy)
                .reports
                .is_empty()
        );
        assert_eq!(
            Peers::read(&worker.state.lock().links, &next, policy)
                .available(&next, policy, &spec, &plan),
            1
        );
        let mut spoof = Peers::read(&worker.state.lock().links, &v, policy);
        spoof.0[0].0 = worker.db.identity().id();
        assert_eq!(spoof.available(&v, policy, &spec, &plan), 1);
        assert!(spoof.activity(&v, policy).reports.is_empty());
        drop(first);
        worker.sync_one(&ea).await?;
        assert_eq!(slots(&plan), 1);
        assert_eq!(worker.dashboard(Some(&p))?["peer_work"], json!([]));
        tokio::try_join!(a.close(), b.close())?;
        Ok(())
    }
}
