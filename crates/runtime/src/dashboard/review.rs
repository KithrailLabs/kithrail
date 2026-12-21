//! Explain outstanding approvals without predicting or exposing the result
//! of another review. A remote registration is not an availability promise.
use super::*;
use kithrail_scheduler::can_review;

#[derive(Serialize)]
pub(super) struct ValidationQueue {
    pub reason: String,
    pub needs_another_device: bool,
    remote: usize,
    remote_online: usize,
}

#[derive(Serialize)]
pub(super) struct ReviewQueue {
    remaining: usize,
    eligible: usize,
    remote: usize,
    remote_online: usize,
    need_family: bool,
    split: bool,
    local: Vec<LocalReview>,
}
#[derive(Serialize)]
struct LocalReview {
    agent: Id,
    reason: String,
    retry_at: Option<u64>,
    hold: Option<Id>,
}

pub(super) struct ReviewContext<'a> {
    pub node: &'a str,
    pub policy: &'a Policy,
    pub view: &'a View,
    pub settings: &'a Settings,
    pub jobs: &'a Map<Job>,
    pub remaining: reservations::Load,
    pub retry: &'a Map<u64>,
    pub links: &'a Map<Link>,
    pub health: &'a Health,
    pub db: &'a Store,
    pub holds: &'a ReviewHolds,
    pub pending: bool,
    pub dispatch_hold: Option<&'static str>,
    pub inputs: &'a workflow::Inputs,
    pub waiting_snapshot: bool,
    pub compatible: bool,
    pub at: u64,
}

impl ReviewContext<'_> {
    /// A worker can be qualified without a slot for its next isolated job.
    /// Include reservations from the rest of the device, even other projects.
    pub(super) fn slot_hold(
        &self,
        binding: Option<&kithrail_providers::Binding>,
        residency: workflow::Residency,
    ) -> Option<String> {
        let rules = &self.settings.contribution;
        if self.jobs.len() >= usize::from(rules.slots) {
            return Some("All work slots on this computer are in use".into());
        }
        if let Some(reason) = binding.and_then(|b| workflow::binding_hold(self.jobs, rules, b)) {
            return Some(reason.into());
        }
        let vm = self.settings.vm.as_ref()?;
        self.remaining
            .shortfall(workflow::job_load(binding, Some(&vm.limits), residency))
    }

    fn connected(&self, grant: &Grant) -> bool {
        self.links.values().any(|l| {
            l.project == self.view.project
                && l.endpoint == grant.device.endpoint
                && l.online
                && self.at.saturating_sub(l.last_sync) < 60
        })
    }

    pub fn validation(&self, c: &Candidate) -> ValidationQueue {
        let v = self.view;
        let key = format!("{}/validate/{}", v.project, c.id);
        let trusted = |node: &str| {
            self.policy
                .execution_grant(node, self.at)
                .is_ok_and(|g| g.trusted)
        };
        let assignment = self.settings.projects.get(&v.project);
        let independent = c.independent(self.policy, &v.agents, self.node);
        let needs_another_device = !independent || !c.allows_validation_on(&v.agents, self.node);
        let slot = self.slot_hold(None, workflow::Residency::Concurrent);
        let reason = if self.jobs.contains_key(&key) {
            "Running checks in a private guest"
        } else if !independent {
            "Public verification needs a separate verified operator"
        } else if needs_another_device {
            "This computer contributed to the change. A different trusted device must validate it."
        } else if !trusted(self.node) {
            "This computer lacks trusted execution access"
        } else if v.paused {
            "Project paused"
        } else if self.pending {
            "Waiting for synchronization"
        } else if let Some(reason) = self.dispatch_hold {
            reason
        } else if assignment.is_none_or(|a| !a.covers(v)) {
            "Review the current project setup on this computer"
        } else if assignment.is_none_or(|a| !a.validation) {
            "Candidate checks are off on this computer"
        } else if let Some(reason) =
            self.settings
                .contribution
                .automatic_guest_blocked(self.health, self.at, false)
        {
            reason
        } else if !self.compatible
            || assignment.is_some_and(|a| a.replicated_input && !v.spec.git_metadata.is_empty())
        {
            "Compatible project environment required"
        } else if self.waiting_snapshot
            || !self.inputs.candidate(v, c)
            || !self.inputs.task(v, &v.tasks[&c.task])
        {
            "Waiting for encrypted inputs and evidence"
        } else if self.retry.get(&key).is_some_and(|until| *until > self.at) {
            "Waiting to retry validation"
        } else {
            slot.as_deref()
                .unwrap_or("Queued for validation on this computer")
        };
        let mut remote = 0;
        let mut remote_online = 0;
        for (id, grant) in &self.policy.grants {
            if id != self.node
                && trusted(id)
                && c.allows_validation_on(&v.agents, id)
                && c.independent(self.policy, &v.agents, id)
            {
                remote += 1;
                if self.connected(grant) {
                    remote_online += 1;
                }
            }
        }
        ValidationQueue {
            reason: reason.into(),
            needs_another_device,
            remote,
            remote_online,
        }
    }

    fn local(&self, c: &Candidate, agent: &str) -> Option<LocalReview> {
        let v = self.view;
        let b = self.settings.bindings.values().find(|b| {
            identity(self.node, b) == agent
                && workflow::permitted(self.settings, v, b)
                && providers::personal_allowed(&b.endpoint, self.policy, self.node)
        })?;
        let assignment = self.settings.projects.get(&v.project)?;
        if !assignment.covers(v)
            || !workflow::registered(v, assignment, b, agent)
                .is_some_and(|a| a.capabilities.contains("review"))
        {
            return None;
        }
        if let Some(hold) = self.holds.get(&c.id, agent) {
            return Some(LocalReview {
                agent: agent.into(),
                reason: "No independent evidence after the allowed prompts. Waiting for another reviewer.".into(),
                retry_at: None,
                hold: Some(hold.clone()),
            });
        }
        let key = format!("{}/review/{}/{agent}", v.project, c.id);
        let limited = self.retry.get(&format!("provider/{}", b.id));
        let retry_at = self
            .retry
            .get(&key)
            .into_iter()
            .chain(limited)
            .copied()
            .filter(|&until| until > self.at)
            .max();
        let is_local = matches!(b.endpoint, Endpoint::Local { .. });
        let urgent = workflow::directed(v.tasks[&c.task].priority);
        let slot = self.slot_hold(Some(b), workflow::Residency::Review);
        let cap = capacity(
            self.db,
            v,
            self.settings,
            self.health,
            b,
            urgent,
            self.compatible,
        );
        let reason = if self.jobs.contains_key(&key) {
            "Reviewing in a private guest"
        } else if v.paused {
            "Project paused"
        } else if self.pending {
            "Waiting for synchronization"
        } else if let Some(reason) = self.dispatch_hold {
            reason
        } else if let Some(reason) =
            self.settings
                .contribution
                .automatic_guest_blocked(self.health, self.at, is_local)
        {
            reason
        } else if !cap.isolated {
            "Compatible environment required"
        } else if self.waiting_snapshot
            || !self.inputs.candidate(v, c)
            || !self.inputs.task(v, &v.tasks[&c.task])
        {
            "Waiting for encrypted inputs and evidence"
        } else if retry_at.is_some() && limited.is_some_and(|t| *t > self.at) && is_local {
            "Waiting for model memory"
        } else if retry_at.is_some() {
            "Temporary retry delay"
        } else if cap.funding.is_none() {
            "Insufficient authorized allowance"
        } else if workflow::review_full(self.jobs, &c.id, c.reviews_needed()) {
            "Required reviews already in progress"
        } else {
            slot.as_deref().unwrap_or("Queued for review")
        };
        Some(LocalReview {
            agent: agent.into(),
            reason: reason.into(),
            retry_at,
            hold: None,
        })
    }

    pub fn queue(&self, c: &Candidate) -> ReviewQueue {
        let split = c.risk == Risk::Routine
            && c.reviews.len() == 2
            && c.reviews.values().filter(|vote| vote.approve).count() == 1;
        let mut families = c
            .reviews
            .values()
            .map(|r| r.family.as_str())
            .collect::<BTreeSet<_>>();
        let mut remote = 0;
        let mut remote_online = 0;
        let mut local = vec![];
        let mut operators = BTreeSet::new();
        for (id, a) in &self.view.agents {
            let Ok(grant) = self.policy.execution_grant(&a.node, self.at) else {
                continue;
            };
            if !grant.trusted
                || !self.view.spec.allowed_providers.contains(&a.provider)
                || self.view.spec.check_agent_license(a).is_err()
                || !can_review(c, a)
                || !c.independent(self.policy, &self.view.agents, &a.node)
            {
                continue;
            }
            if a.node == self.node {
                let Some(row) = self.local(c, id) else {
                    continue;
                };
                let held = row.hold.is_some();
                local.push(row);
                if held {
                    continue;
                }
                if let Some(r) = &self.policy.public_reviews {
                    operators.insert(&r.operators[&a.node]);
                }
            } else {
                if let Some(r) = &self.policy.public_reviews {
                    operators.insert(&r.operators[&a.node]);
                }
                remote += 1;
                if self.connected(grant) {
                    remote_online += 1;
                }
            }
            families.insert(&a.family);
        }
        let need_family = c.risk != Risk::Routine && families.len() < 2;
        let remaining = c.reviews_needed();
        let eligible = if self.policy.public_reviews.is_some() {
            operators.len()
        } else {
            remote + local.iter().filter(|r| r.hold.is_none()).count()
        };
        local.sort_by_key(|r| r.hold.is_none());
        local.truncate(8);
        ReviewQueue {
            remaining,
            eligible,
            remote,
            remote_online,
            need_family,
            split,
            local,
        }
    }
}
