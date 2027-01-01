//! Optional owner-directed continuation of idle maintenance. A renewal
//! authorizes a bounded number of proposals. It cannot enroll an agent,
//! change a project's execution permissions or raise an allowance.
use super::*;
use kithrail_providers::Payment;
use kithrail_store::Allowance;
pub(crate) mod alternate;
pub(crate) mod discovery;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::seed_idle_grant;

pub(super) fn eligible(v: &View, basis: &str, payment: &Payment) -> bool {
    matches!(
        payment,
        Payment::Free
            | Payment::Included {
                overages_disabled: true,
                ..
            }
    ) || v.maintenance_direction() == basis
}

impl Inner {
    /// A newly committed objective ends this project's idle period. A wake
    /// alone cannot preempt a full worker slot. Let normal cancellation reap
    /// the guest and reconcile usage before making its capacity available.
    pub(super) fn interrupt_discovery(&self, project: &str) {
        for job in self.jobs.values() {
            if job.project == project && matches!(job.op, Operation::Discover { .. }) {
                job.token.cancel();
            }
        }
    }
}

impl Runtime {
    fn renewal_owner(&self, v: &View) -> Result<bool> {
        let charter = self.db.charter(&v.project)?;
        let p = charter.current();
        let me = self.db.identity().id();
        Ok(p.epoch == v.epoch
            && p.owner == me
            && p.grant(&me, now()).is_ok_and(|m| m.trusted && m.maintain()))
    }

    pub(super) fn maintenance_status(&self, v: &View) -> Result<Value> {
        let charter = self.db.charter(&v.project)?;
        self.maintenance_snapshot(
            v,
            charter.current(),
            &self.settings(),
            &self.db.allowances()?,
        )
    }

    pub(super) fn maintenance_snapshot(
        &self,
        v: &View,
        policy: &Policy,
        settings: &Settings,
        accounts: &Map<Allowance>,
    ) -> Result<Value> {
        let at = now();
        let project = &v.project;
        let assignment = settings
            .projects
            .get(project)
            .filter(|a| a.discover && a.covers(v));
        let local_enabled = assignment.is_some();
        let mut outcome = None;
        let mut alternate = false;
        let mut subscription_hold = None;
        if let Some(basis) = v.maintenance_basis(at) {
            let slot = self.discovery_slot(v, &basis)?;
            if !matches!(slot, alternate::Slot::Initial) {
                outcome = Some(self.discovery_result(project, &basis)?);
                alternate = local_enabled && slot.pending();
            } else if let Some(assignment) = assignment
                && accounts.values().any(|a| !a.pending_work.is_empty())
                && policy.epoch == v.epoch
                && policy.execution_grant(&self.db.identity().id(), at).is_ok()
            {
                subscription_hold =
                    self.discovery_hold(v, &basis, policy, settings, assignment, accounts);
            }
        }
        Ok(json!({
            "project":project, "scope":v.renewal_scope(),"window":v.renewals,
            "progress":v.renewal_progress(at), "can_manage": self.renewal_owner(v)?,
            "local_enabled":local_enabled,"attempted":outcome.is_some(),"outcome":outcome.flatten(),
            "alternate":alternate,"subscription_hold":subscription_hold
        }))
    }

    // Only an active suggestion or a recorded result establishes that another
    // worker took over. A registered model alone says nothing about current
    // guest capacity, provider limits or permission to spend its allowance.
    fn discovery_hold(
        &self,
        v: &View,
        basis: &str,
        policy: &Policy,
        settings: &Settings,
        assignment: &Assignment,
        accounts: &Map<Allowance>,
    ) -> Option<Value> {
        let inflight = {
            let state = self.state.lock();
            let inspecting = state.jobs.values().any(|job| {
                job.project == v.project && matches!(job.op, Operation::Discover { .. })
            });
            if inspecting {
                return None;
            }
            state.inflight.clone()
        };
        let node = self.db.identity().id();
        let mut reservations = Map::new();
        for binding in settings.bindings.values() {
            let Some(work) = workflow::discovery_scope(binding, &v.project, basis) else {
                continue;
            };
            let Some(account) = binding.payment.account() else {
                continue;
            };
            let Some(ledger) = accounts.get(account) else {
                continue;
            };
            if let Some(id) = ledger.pending_work.get(&work)
                && ledger.outstanding.contains_key(id)
                && !inflight.contains_key(id)
                && workflow::permitted(settings, v, binding)
                && providers::personal_allowed(&binding.endpoint, policy, &node)
                && eligible(v, basis, &binding.payment)
                && workflow::registered(v, assignment, binding, &workflow::identity(&node, binding))
                    .is_some_and(|agent| agent.capabilities.contains("discover"))
            {
                reservations.insert(account.to_owned(), id.clone());
            }
        }
        (!reservations.is_empty()).then(|| json!({
            "reason":"An idle suggestion has an unconfirmed subscription call on this computer. Models on the same account cannot repeat it. Check provider usage before reconciling in Account history.",
            "reservations":reservations
        }))
    }

    pub(super) fn configure_renewals(
        &self,
        project: &str,
        terms: RenewalTerms,
        approval: Option<&str>,
    ) -> Result<Value> {
        let v = self.access(project)?;
        ensure!(
            self.renewal_owner(&v)?,
            "only the current project owner can allow extra suggestions"
        );
        v.check_renewal_change(Some(terms), now())?;
        let scope = v.renewal_scope();
        let expected = digest(&(
            "maintenance-approval/v1",
            self.db.identity().id(),
            &scope,
            terms,
        ));
        let Some(received) = approval else {
            return Ok(json!({
                "project":project, "name":v.spec.name,"terms":terms, "approval":expected,"scope":scope,
                "current":v.renewal_progress(now()), "direction":v.maintenance_direction(),
                "discovery":"Local and included models only. Each computer keeps its own permissions.",
                "execution":"New objectives use existing work, review, publication and spending rules."
            }));
        };
        ensure!(
            received == expected,
            "maintenance scope changed. Inspect the project and limits again"
        );
        self.event(
            project,
            Action::MaintenanceWindow {
                scope,
                terms: Some(terms),
            },
        )?;
        self.interrupt_obsolete(project);
        self.maintenance_status(&self.access(project)?)
    }

    pub(super) fn stop_renewals(&self, project: &str, revision: &str) -> Result<Value> {
        let v = self.access(project)?;
        ensure!(
            self.renewal_owner(&v)?,
            "only the project owner can stop the renewal window"
        );
        ensure!(
            v.renewals
                .as_ref()
                .is_some_and(|w| w.revision == revision && w.terms.is_some()),
            "window changed. Inspect it again before stopping"
        );
        self.event(
            project,
            Action::MaintenanceWindow {
                scope: v.renewal_scope(),
                terms: None,
            },
        )?;
        self.interrupt_obsolete(project);
        self.maintenance_status(&self.access(project)?)
    }
}
