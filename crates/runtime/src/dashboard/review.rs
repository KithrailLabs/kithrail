//! Explain outstanding approvals without predicting or exposing the result
//! of another review. A remote registration is not an availability promise.
use super::*;
use kithrail_scheduler::qualified_reviewer;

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
    review_test_needed: bool,
    #[serde(skip)]
    provider_blocked: bool,
}
impl LocalReview {
    fn held(&self) -> bool {
        self.hold.is_some() || self.review_test_needed || self.provider_blocked
    }
}

fn review_delay(
    retry: &Map<u64>,
    key: &str,
    binding: &str,
    local: bool,
    at: u64,
) -> Option<(u64, &'static str)> {
    let until = retry
        .get(key)
        .into_iter()
        .chain(retry.get(&format!("provider/{binding}")))
        .copied()
        .filter(|&until| until > at)
        .max()?;
    // A binding delay can also mean missing weights. Only a marked
    // interruption of this review identifies a load-related delay.
    let reason = if local && workflow::load_retry::until(retry, key, at) == Some(until) {
        "Waiting after repeated CPU or GPU interruptions"
    } else {
        "Temporary retry delay"
    };
    Some((until, reason))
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
    pub screening: &'a trials::ReviewRestrictions,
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
        let b = workflow::review_registration(self.settings, v, self.policy, self.node, agent)?;
        // A retry cannot clear a failed private test. Preserve the underlying
        // retry record until this model is eligible to review again.
        if let Some(reason) = self.screening.reason(agent) {
            return Some(LocalReview {
                agent: agent.into(),
                reason: reason.into(),
                retry_at: None,
                hold: None,
                review_test_needed: true,
                provider_blocked: false,
            });
        }
        if let Some(hold) = self.holds.get(&c.id, agent) {
            return Some(LocalReview {
                agent: agent.into(),
                reason: self.holds.explanation(hold),
                retry_at: None,
                hold: Some(hold.clone()),
                review_test_needed: false,
                provider_blocked: false,
            });
        }
        let key = format!("{}/review/{}/{agent}", v.project, c.id);
        let is_local = matches!(b.endpoint, Endpoint::Local { .. });
        let delay = review_delay(self.retry, &key, &b.id, is_local, self.at);
        let running = self.jobs.contains_key(&key);
        let provider_paused = self
            .settings
            .contribution
            .provider_slots
            .paused(b.endpoint.kind());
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
        // Capacity checks the shared allowance. Dispatch additionally checks
        // unresolved calls for this candidate and reviewer. An active review
        // may itself hold the last call and still fills its independent seat.
        let minimum = self.holds.minimum(&c.id, agent, b, self.settings);
        let (pending_call, short) = workflow::review_scope(b, &v.project, &c.id, agent)
            .filter(|_| !running)
            .map(|work| {
                b.payment
                    .account()
                    .and_then(|account| self.db.allowance(account).ok())
                    .map_or((false, true), |ledger| {
                        (
                            ledger.pending_work.contains_key(&work),
                            ledger.available(self.at, urgent).units < minimum,
                        )
                    })
            })
            .unwrap_or_default();
        let provider_blocked = !running
            && (provider_paused
                || pending_call
                || short
                || delay.is_some()
                || cap.funding.is_none());
        let budget;
        let reason = if running {
            "Reviewing in a private guest"
        } else if provider_paused {
            workflow::PROVIDER_PAUSED
        } else if v.paused {
            "Project paused"
        } else if self.pending {
            "Waiting for synchronization"
        } else if pending_call {
            "Reconcile the previous subscription call for this review"
        } else if let Some(reason) = self.dispatch_hold {
            reason
        } else if let Some(reason) = self
            .settings
            .contribution
            .automatic_guest_blocked(self.health, self.at, is_local)
            .or_else(|| workflow::accelerator_hold(&self.settings.contribution, self.health, b))
        {
            reason
        } else if !cap.isolated {
            "Compatible environment required"
        } else if self.waiting_snapshot
            || !self.inputs.candidate(v, c)
            || !self.inputs.task(v, &v.tasks[&c.task])
        {
            "Waiting for encrypted inputs and evidence"
        } else if let Some((_, reason)) = delay {
            reason
        } else if short && minimum > 1 {
            budget = format!(
                "Waiting for at least {minimum} included calls to review the complete change"
            );
            &budget
        } else if cap.funding.is_none() || short {
            "Insufficient authorized allowance"
        } else if workflow::review_full(self.jobs, &c.id, c.reviews_needed()) {
            "Required reviews already in progress"
        } else {
            slot.as_deref().unwrap_or("Queued for review")
        };
        Some(LocalReview {
            agent: agent.into(),
            reason: reason.into(),
            retry_at: delay.map(|(until, _)| until),
            hold: None,
            review_test_needed: false,
            provider_blocked,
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
            if !qualified_reviewer(self.view, self.policy, c, id, a, self.at) {
                continue;
            }
            if a.node == self.node {
                let Some(row) = self.local(c, id) else {
                    continue;
                };
                let held = row.held();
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
            remote + local.iter().filter(|r| !r.held()).count()
        };
        local.sort_by_key(|r| !r.held());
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

#[test]
fn review_delay_reports_only_the_cause_of_the_active_deadline() {
    let key = "rail/review/change/agent";
    let read = |retry: &Map<u64>, at| review_delay(retry, key, "local", true, at);
    let mut retry = Map::from([("provider/local".into(), 190)]);
    // Missing weights and memory pressure share a binding delay. Its
    // deadline alone cannot identify the cause.
    assert_eq!(read(&retry, 100), Some((190, "Temporary retry delay")));
    assert_eq!(read(&retry, 190), None);
    retry.insert(key.into(), 145);
    retry.insert(format!("{key}/load-hold"), 145);
    assert_eq!(read(&retry, 100), Some((190, "Temporary retry delay")));
    retry.insert("provider/local".into(), 130);
    assert_eq!(
        read(&retry, 100),
        Some((145, "Waiting after repeated CPU or GPU interruptions"))
    );
    assert_eq!(read(&retry, 145), None);
}
