//! Read-only projection of unknown subscription results. Account aliases and
//! reservation IDs belong only in local status, never in the signed project.
use super::*;
use kithrail_providers::Payment;
use kithrail_store::Allowance;

const PLAN: &str = "Planning is waiting on an unconfirmed subscription call on this computer. Check the provider’s usage before reconciling it in Account history. Another authorized planner can take over.";
const PROFILE: &str = "This model’s introduction is on hold across projects on this computer. Check the provider’s usage before reconciling the call in Account history.";

#[derive(Serialize)]
struct Hold {
    reason: &'static str,
    reservations: Map<Id>,
}

#[derive(Default, Serialize)]
pub(super) struct SubscriptionHolds {
    planning: Map<Hold>,
    introductions: Map<Hold>,
}

#[derive(Clone, Copy)]
pub(super) enum Scope<'a> {
    Dashboard(&'a Map<coverage::Allowance>),
    Outcome(&'a str),
}

impl Runtime {
    /// A report can be shared. Only the dashboard receives local identifiers.
    pub(crate) fn planning_hold(
        &self,
        view: &View,
        policy: &Policy,
        settings: &Settings,
        accounts: &Map<Allowance>,
        objective: &str,
    ) -> Result<Option<&'static str>> {
        let holds =
            self.subscription_holds(view, policy, settings, accounts, Scope::Outcome(objective))?;
        Ok(holds.planning.get(objective).map(|hold| hold.reason))
    }

    pub(super) fn subscription_holds(
        &self,
        view: &View,
        policy: &Policy,
        settings: &Settings,
        accounts: &Map<Allowance>,
        scope: Scope<'_>,
    ) -> Result<SubscriptionHolds> {
        let mut result = SubscriptionHolds::default();
        if !accounts.values().any(|a| !a.pending_work.is_empty()) {
            return Ok(result);
        }
        let node = self.db.identity().id();
        let at = now();
        let Some(assignment) = settings.projects.get(&view.project).filter(|a| {
            a.covers(view)
                && policy.epoch == view.epoch
                && policy.execution_grant(&node, at).is_ok()
        }) else {
            return Ok(result);
        };
        let (inflight, jobs, ready, peers) = {
            let state = self.state.lock();
            let ready = state
                .adapters
                .keys()
                .filter(|id| {
                    state
                        .retry
                        .get(&format!("provider/{id}"))
                        .is_none_or(|t| *t <= at)
                })
                .cloned()
                .collect::<BTreeSet<_>>();
            (
                state.inflight.clone(),
                state.jobs.clone(),
                ready,
                coordination::Peers::read(&state.links, view, policy),
            )
        };
        let pending = |account: &str, work: &str| {
            let ledger = accounts.get(account)?;
            ledger
                .pending_work
                .get(work)
                .filter(|id| ledger.outstanding.contains_key(*id) && !inflight.contains_key(*id))
        };
        // Only the project permissions and registration used by dispatch
        // matter here. A specialty, score or suggested role grants nothing.
        let mut planners = Vec::new();
        for binding in settings.bindings.values() {
            if !workflow::permitted(settings, view, binding)
                || !providers::personal_allowed(&binding.endpoint, policy, &node)
            {
                continue;
            }
            let agent = identity(&node, binding);
            if view.retired_agents.contains_key(&agent) {
                continue;
            }
            if let Some(known) = workflow::registered(view, assignment, binding, &agent) {
                if known.capabilities.contains("plan") || known.capabilities.contains("classify") {
                    let account = match &binding.payment {
                        Payment::Included { account, .. } => Some(account.as_str()),
                        _ => None,
                    };
                    let available = ready.contains(&binding.id)
                        && !settings
                            .contribution
                            .provider_slots
                            .paused(binding.endpoint.kind());
                    let budget = available.then(|| match scope {
                        Scope::Dashboard(allowances) => allowances[&binding.id],
                        Scope::Outcome(_) => coverage::Allowance::inspect(&self.db, binding),
                    });
                    planners.push((account, budget));
                }
            } else if matches!(scope, Scope::Dashboard(_))
                && let Some(work) = workflow::profile_scope(binding, &agent)
                && let Some(account) = binding.payment.account()
                && let Some(id) = pending(account, &work)
                && !jobs
                    .values()
                    .any(|j| matches!(j.op, Operation::Connect) && j.agent.as_ref() == Some(&agent))
                && !self
                    .db
                    .local::<Profile>(&workflow::profile_key(&agent))?
                    .is_some_and(|p| prompts::full_name(&p.name))
            {
                result.introductions.insert(
                    binding.id.clone(),
                    Hold {
                        reason: PROFILE,
                        reservations: Map::from([(account.into(), id.clone())]),
                    },
                );
            }
        }
        if !planners.iter().any(|(account, _)| account.is_some()) {
            return Ok(result);
        }
        let spec = digest(&view.spec);
        for o in view
            .objectives
            .values()
            .filter(|o| !matches!(scope, Scope::Outcome(id) if o.id != id) && view.needs_plan(o))
        {
            let key = workflow::plan_key(&view.project, &o.id, o.revision);
            let mut reservations = Map::new();
            let urgent = workflow::directed(o.priority);
            for &(account, budget) in &planners {
                if let Some(account) = account
                    && let Some(id) = pending(account, &key)
                {
                    reservations.insert(account.to_owned(), id.clone());
                } else if budget.is_some_and(|b| if urgent { b.directed } else { b.general }) {
                    // An authorized local model or a separate allowance can
                    // take over. No owner action is required to get a plan.
                    reservations.clear();
                    break;
                }
            }
            if reservations.is_empty()
                || !goals::can_plan(view, o)
                || jobs.values().any(|j| {
                    j.project == view.project
                        && matches!(
                            &j.op, Operation::Plan { objective, revision }
                            if *objective == o.id && *revision == o.revision
                        )
                })
            {
                continue;
            }
            let operation = Operation::Plan {
                objective: o.id.clone(),
                revision: o.revision,
            };
            if peers.available(view, policy, &spec, &operation) > 0 {
                result.planning.insert(
                    o.id.clone(),
                    Hold {
                        reason: PLAN,
                        reservations,
                    },
                );
            }
        }
        Ok(result)
    }
}
