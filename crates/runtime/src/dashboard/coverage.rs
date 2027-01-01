//! A local inventory for setup, before an objective has a concrete task.
//! Keep transient scheduling, validation and publication separate. Another
//! peer's signed agent description cannot tell us its budget or availability.
use super::*;
use kithrail_providers::Binding;

#[derive(Clone, Copy)]
pub(super) struct Allowance {
    pub general: bool,
    pub directed: bool,
}

impl Allowance {
    pub(super) fn inspect(db: &Store, b: &Binding) -> Self {
        // exposure() tries the reservation against a copy of the ledger.
        let general = exposure(db, b, false).is_ok();
        Self {
            general,
            directed: general || exposure(db, b, true).is_ok(),
        }
    }

    // Assistance always uses the ordinary allowance, even on a human
    // objective. Idle suggestions cannot draw on the reserve either.
    fn covers(self, role: &str) -> bool {
        match role {
            "assist" | "discover" => self.general,
            _ => self.directed,
        }
    }
}

#[derive(Default, Serialize)]
pub struct Roles {
    agents: usize,
    planners: usize,
    authors: usize,
    reviewers: usize,
    independent: usize,
    visual: usize,
    assistants: usize,
    discovery: usize,
    covered: bool,
    #[serde(skip)]
    overlapping: bool,
}

impl Roles {
    fn apply_operator_policy(&mut self, identified: bool) {
        if !identified {
            self.authors = 0;
            self.assistants = 0;
        }
        // This inventory is local. Even disjoint agents on this computer
        // share one operator. If any authorship is possible, a routine
        // change made here needs both reviews from other operators.
        self.independent = usize::from(self.authors == 0 && self.reviewers != 0);
        self.covered = false;
    }

    fn add(&mut self, agent: &Agent, trusted: bool, discover: bool, budget: Allowance) {
        let has = |role: &str| budget.covers(role) && agent.capabilities.contains(role);
        // Count general authors only. Domain specialists can still handle
        // matching tasks. Document drafting gets "implement" via scoped().
        let author = has("implement");
        let reviewer = trusted && has("review");
        self.agents += 1;
        self.planners += usize::from(has("plan") || has("classify"));
        self.authors += usize::from(author);
        self.reviewers += usize::from(reviewer);
        self.visual += usize::from(reviewer && agent.visual_review());
        self.assistants += usize::from(has("assist"));
        self.discovery += usize::from(discover && has("discover"));
        // Show the minimum after any single general author takes the work.
        // Co-authorship, high risk, split votes and visual evidence can
        // require additional people and are checked per actual candidate.
        self.overlapping |= author && reviewer;
        self.independent = self.reviewers - usize::from(self.overlapping);
        self.covered = self.planners > 0 && self.authors > 0 && self.independent >= 2;
    }
}

#[derive(Default, Serialize)]
pub struct Coverage {
    #[serde(skip)]
    pub(super) available: BTreeSet<&'static str>,
    enrolled: bool,
    operator_reviews: bool,
    operator_missing: bool,
    pub(super) validation: bool,
    visual_checks: bool,
    pending: usize,
    restricted: usize,
    provider_paused: usize,
    delayed: usize,
    unfunded: usize,
    review_test_needed: usize,
    pub general: Roles,
    pub directed: Roles,
    /// The same ordinary allowance, without depending on a hosted provider.
    pub local_models: Roles,
}

pub(super) struct Inventory<'a> {
    pub node: &'a str,
    pub settings: &'a Settings,
    pub adapters: &'a BTreeSet<Id>,
    pub allowances: &'a Map<Allowance>,
    pub retry: &'a Map<u64>,
    pub at: u64,
}

impl Inventory<'_> {
    pub fn inspect(
        &self,
        v: &View,
        grant: &Grant,
        policy: &Policy,
        screening: &trials::ReviewRestrictions,
    ) -> Coverage {
        let mut report = Coverage {
            visual_checks: v.spec.checks.iter().any(|c| c.visual),
            ..Default::default()
        };
        let Some(assignment) = self
            .settings
            .projects
            .get(&v.project)
            .filter(|a| grant.can_execute() && a.covers(v))
        else {
            return report;
        };
        report.enrolled = true;
        report.operator_reviews = policy.public_reviews.is_some();
        report.operator_missing = !policy.author_identified(self.node);
        let reviewer = policy.evaluator(self.node, self.at).is_some();
        report.validation = assignment.validation && reviewer;
        let mut counted = BTreeSet::new();
        for b in self
            .settings
            .bindings
            .values()
            .filter(|b| !b.disabled && b.projects.contains(&v.project))
        {
            if !workflow::permitted(self.settings, v, b)
                || !providers::personal_allowed(&b.endpoint, policy, self.node)
            {
                report.restricted += 1;
                continue;
            }
            if self
                .settings
                .contribution
                .provider_slots
                .paused(b.endpoint.kind())
            {
                report.provider_paused += 1;
                continue;
            }
            let id = identity(self.node, b);
            let budget = self.allowances[&b.id];
            if !self.adapters.contains(&b.id) || !budget.directed {
                report.unfunded += 1;
                continue;
            }
            if self
                .retry
                .get(&format!("provider/{}", b.id))
                .is_some_and(|until| *until > self.at)
            {
                report.delayed += 1;
                continue;
            }
            let Some(agent) = workflow::registered(v, assignment, b, &id) else {
                report.pending += 1;
                continue;
            };
            if !budget.general
                && !agent.capabilities.is_empty()
                && !agent.capabilities.iter().any(|role| budget.covers(role))
            {
                report.unfunded += 1;
                continue;
            }
            let held = reviewer
                && agent.capabilities.contains("review")
                && screening.reason(&id).is_some();
            if counted.insert(id) {
                report.review_test_needed += usize::from(held);
                let reviewer = reviewer && !held;
                report.available.extend(
                    trials::team::available_roles(agent, reviewer, !report.operator_missing)
                        .filter(|role| budget.covers(role)),
                );
                report
                    .directed
                    .add(agent, reviewer, assignment.discover, budget);
                if budget.general {
                    report
                        .general
                        .add(agent, reviewer, assignment.discover, budget);
                    if matches!(&b.endpoint, Endpoint::Local { .. }) {
                        report
                            .local_models
                            .add(agent, reviewer, assignment.discover, budget);
                    }
                }
            }
        }
        if report.operator_reviews {
            for roles in [
                &mut report.general,
                &mut report.directed,
                &mut report.local_models,
            ] {
                roles.apply_operator_policy(!report.operator_missing);
            }
        }
        report
    }
}
