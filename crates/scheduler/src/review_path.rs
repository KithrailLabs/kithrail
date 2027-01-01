//! Estimate the independent reviewers a proposed assignment would leave.
//! A registration is evidence of a possible reviewer, never a promise of
//! availability. Signed validation and review remain the only acceptance path.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ReviewPath {
    pub eligible: usize,
    pub required: usize,
    pub groups: bool,
    pub validator: bool,
    pub families: bool,
    pub adjusted: bool,
}

impl ReviewPath {
    pub fn feasible(&self) -> bool {
        self.eligible >= self.required && self.validator && self.families
    }
}

fn trusted(policy: &Policy, node: &str, at: u64) -> bool {
    policy
        .grants
        .get(node)
        .is_some_and(|grant| grant.active(at) && grant.trusted && grant.can_execute())
}

fn group<'a>(policy: &'a Policy, node: &'a str) -> Option<&'a str> {
    let Some(roster) = &policy.public_reviews else {
        return Some(node);
    };
    let group = roster.operators.get(node)?;
    (!roster.excluded.contains(group)).then_some(group)
}

fn reviewer(view: &View, policy: &Policy, id: &str, a: &Agent, at: u64) -> bool {
    !view.retired_agents.contains_key(id)
        && a.capabilities.contains("review")
        && trusted(policy, &a.node, at)
        && view.spec.allowed_providers.contains(&a.provider)
        && view.spec.check_agent_license(a).is_ok()
}

/// Only currently authorized agents can provide another vote. A historical
/// vote survives retirement, but a retired profile cannot fill another seat.
pub fn qualified_reviewer(
    view: &View,
    policy: &Policy,
    c: &Candidate,
    id: &str,
    a: &Agent,
    at: u64,
) -> bool {
    reviewer(view, policy, id, a, at)
        && independent_reviewer(c, id, &a.family)
        && c.independent(policy, &view.agents, &a.node)
}

/// Count potential votes still missing for a signed candidate. Include any
/// already-cast family vote even if that reviewer has since retired.
pub fn remaining_reviewers(
    view: &View,
    policy: &Policy,
    c: &Candidate,
    at: u64,
    available: impl Fn(&str, &Agent) -> bool,
) -> ReviewPath {
    let groups = policy.public_reviews.is_some();
    let mut eligible = BTreeSet::new();
    let mut families: BTreeSet<_> = c.reviews.values().map(|r| r.family.as_str()).collect();
    for (id, a) in &view.agents {
        if qualified_reviewer(view, policy, c, id, a, at)
            && available(id, a)
            && let Some(seat) = group(policy, &a.node)
        {
            eligible.insert(if groups { seat } else { id.as_str() });
            families.insert(a.family.as_str());
        }
    }
    ReviewPath {
        eligible: eligible.len(),
        required: c.reviews_needed(),
        groups,
        validator: c.validator.is_some(),
        families: c.risk == Risk::Routine || families.len() >= 2,
        adjusted: false,
    }
}

// Leave-one-out counts shared by authorship, assistance and validation.
// Multiple profiles in one public operator group still occupy one seat.
struct Reviewers<'a> {
    seats: BTreeSet<&'a str>,
    families: usize,
    sole_source: BTreeMap<&'a str, usize>,
}

impl<'a> Reviewers<'a> {
    fn count(profiles: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let mut seats = BTreeSet::new();
        let mut family = BTreeMap::new();
        for (seat, model) in profiles {
            seats.insert(seat);
            let entry = family.entry(model).or_insert(Some(seat));
            if *entry != Some(seat) {
                *entry = None;
            }
        }
        let mut sole_source = BTreeMap::new();
        for owner in family.values().flatten() {
            *sole_source.entry(*owner).or_default() += 1;
        }
        Self {
            seats,
            families: family.len(),
            sole_source,
        }
    }

    fn diverse_without(&self, seat: Option<&str>) -> bool {
        let removed = seat
            .and_then(|s| self.sole_source.get(s))
            .copied()
            .unwrap_or_default();
        self.families - removed >= 2
    }
}

/// On a public project the group that runs the checks cannot also review.
/// Rank simultaneous offers by the reviewer groups and families they leave
/// available. This is advisory and never creates a new validation seat.
pub fn validation_preferences(
    view: &View,
    policy: &Policy,
    candidate: &Candidate,
    at: u64,
) -> Map<u32> {
    if policy.public_reviews.is_none()
        || candidate.validator.is_some()
        || !candidate.reviews.is_empty()
    {
        return Map::new();
    }
    let reviewers = Reviewers::count(view.agents.iter().filter_map(|(id, agent)| {
        if !qualified_reviewer(view, policy, candidate, id, agent, at) {
            return None;
        }
        Some((group(policy, &agent.node)?, agent.family.as_str()))
    }));
    policy
        .grants
        .keys()
        .filter_map(|node| {
            let operator = policy.evaluator(node, at)?;
            if !candidate.independent(policy, &view.agents, node)
                || !candidate.allows_validation_on(&view.agents, node)
            {
                return None;
            }
            let priority = if !reviewers.seats.contains(operator) {
                // Leave every potential reviewer available, including a third
                // operator who could resolve a split routine vote.
                2
            } else if candidate.risk == Risk::Routine || reviewers.diverse_without(Some(operator)) {
                1
            } else {
                0
            };
            Some((node.clone(), priority))
        })
        .collect()
}

// Compute the initial seat and family counts once per task. Adding a proposed
// author then needs only lookups, even on a project with many model profiles.
struct Pool<'a> {
    grouped: bool,
    high: bool,
    identified: bool,
    validators: BTreeSet<&'a str>,
    reviewers: Reviewers<'a>,
}

impl<'a> Pool<'a> {
    fn build(
        view: &'a View,
        policy: &'a Policy,
        t: &'a Task,
        reviewers: &[(&'a str, &'a Agent)],
        helpers: Option<&BTreeSet<&'a str>>,
        at: u64,
    ) -> Self {
        let high = t.work.risk != Risk::Routine;
        let grouped = policy.public_reviews.is_some();
        let mut authors = helpers.cloned().unwrap_or_default();
        // Match the authorship rules of Continue, Checkpoint and Submit.
        if let Some(old) = view.recovery(t) {
            authors.insert(old.agent.as_str());
            authors.extend(old.contributors.iter().map(String::as_str));
            if let Some(c) = view.correction(old) {
                authors.extend(c.authors.iter().map(String::as_str));
            }
        } else if let Some(source) = view.ci_draft(t, policy, at) {
            // The first correction after failed CI restores the signed
            // proposal across rounds. A current draft above already carries
            // its own contributors and takes precedence over older work.
            authors.extend(source.authors.iter().map(String::as_str));
        }
        let mut excluded = BTreeSet::new();
        let mut identified = true;
        for id in &authors {
            let Some(agent) = view.agents.get(*id) else {
                identified = false;
                continue;
            };
            identified &= policy.author_identified(&agent.node);
            if (grouped || high)
                && let Some(g) = group(policy, &agent.node)
            {
                excluded.insert(g);
            }
        }
        let validators = policy
            .grants
            .keys()
            .filter(|id| trusted(policy, id, at))
            .filter_map(|id| group(policy, id))
            .filter(|g| !excluded.contains(*g))
            .collect();
        let reviewers = Reviewers::count(reviewers.iter().filter_map(|&(id, agent)| {
            let g = group(policy, &agent.node)?;
            if authors.contains(id) || (grouped && excluded.contains(g)) {
                return None;
            }
            let seat = if grouped { g } else { id };
            Some((seat, agent.family.as_str()))
        }));
        Self {
            grouped,
            high,
            identified,
            validators,
            reviewers,
        }
    }

    fn after(&self, id: &str, a: &Agent, policy: &Policy) -> ReviewPath {
        let g = group(policy, &a.node);
        let seat = if self.grouped { g } else { Some(id) };
        let identified = self.identified && policy.author_identified(&a.node);
        let validators = self.validators.len()
            - usize::from(
                (self.high || self.grouped) && g.is_some_and(|g| self.validators.contains(g)),
            );
        let mut eligible = self.reviewers.seats.len()
            - usize::from(seat.is_some_and(|s| self.reviewers.seats.contains(s)));
        if self.grouped {
            // Every reviewing group is also a potential validator. The
            // validator must remain separate even for routine work.
            eligible = eligible.min(validators.saturating_sub(1));
            if !identified {
                eligible = 0;
            }
        }
        ReviewPath {
            eligible,
            required: if self.high { 3 } else { 2 },
            groups: self.grouped,
            validator: identified && validators > 0,
            families: !self.high || self.reviewers.diverse_without(seat),
            adjusted: false,
        }
    }
}

fn reviewers<'a>(
    view: &'a View,
    policy: &Policy,
    local: &str,
    at: u64,
    local_reviewer: impl Fn(&str) -> bool,
) -> Vec<(&'a str, &'a Agent)> {
    view.agents
        .iter()
        .filter(|(id, a)| {
            (a.node != local || local_reviewer(id)) && reviewer(view, policy, id, a, at)
        })
        .map(|(id, a)| (id.as_str(), a))
        .collect()
}

/// Use the allowance for the prospective review's priority. A free local
/// route has explicit funding too. This forecast neither reserves a call nor
/// overrides role, license, independence or candidate-specific checks.
pub fn funded_local_agents(agents: &[(Agent, Capacity)]) -> BTreeSet<Id> {
    agents
        .iter()
        .filter(|(_, cap)| cap.funding.is_some())
        .map(|(agent, _)| agent.id())
        .collect()
}

fn prior_helpers(view: &View) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut helpers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for m in &view.messages {
        if let Channel::Assistance(t) = &m.channel
            && let Some(id) = &m.agent
            && m.reply_to.is_some()
            && view
                .tasks
                .get(t)
                .is_some_and(|task| m.round == Some(task.round))
        {
            helpers.entry(t).or_default().insert(id);
        }
    }
    helpers
}

/// Advice makes a responder a coauthor. Keep preferred responders in
/// `choices` and return the shortfalls for all choices, including a sole
/// or explicitly named helper. This never removes a job or grants a vote.
pub fn assistance_preferences(
    view: &View,
    policy: &Policy,
    local: &str,
    at: u64,
    local_reviewer: impl Fn(&str) -> bool,
    choices: &mut Map<BTreeSet<Id>>,
) -> Map<Map<ReviewPath>> {
    let mut shortfalls = Map::new();
    if choices.is_empty() {
        return shortfalls;
    }
    let reviewers = reviewers(view, policy, local, at, local_reviewer);
    let helpers = prior_helpers(view);
    // A handoff suspends the claim even before the first edit. Until
    // another worker claims it, reserve the latest waiting author's seat
    // for implementation. This estimate has no effect on signed authorship.
    let mut waiting = BTreeMap::new();
    for m in view.unanswered() {
        if let Channel::Assistance(task) = &m.channel
            && m.handoff.is_some()
            && let Some(agent) = m.agent.as_deref()
        {
            waiting.entry(task.as_str()).or_insert(agent);
        }
    }
    choices.retain(|key, agents| {
        let Some(task) = view.tasks.get(key) else {
            return false;
        };
        let mut authors = helpers.get(key.as_str()).cloned().unwrap_or_default();
        if let Some(author) = view
            .active(key, at)
            .map(|a| a.agent.as_str())
            .or_else(|| waiting.get(key.as_str()).copied())
        {
            authors.insert(author);
        }
        let pool = Pool::build(view, policy, task, &reviewers, Some(&authors), at);
        let count = agents.len();
        let mut missing = Map::new();
        for id in std::mem::take(agents) {
            let Some(a) = view.agents.get(&id) else {
                continue;
            };
            let path = pool.after(&id, a, policy);
            if path.feasible() {
                agents.insert(id);
            } else {
                missing.insert(id, path);
            }
        }
        if count > 1 && agents.is_empty() && missing.len() == count {
            // A peer may join later. Keep as many of the required seats as
            // possible, but never trade a validator or family for a seat.
            // If the best properties conflict or tie, leave merit order alone.
            let seats = missing
                .values()
                .map(|p| p.eligible.min(p.required))
                .max()
                .unwrap_or(0);
            let validator = missing.values().any(|p| p.validator);
            let families = missing.values().any(|p| p.families);
            for (id, p) in &missing {
                if p.eligible.min(p.required) == seats
                    && p.validator == validator
                    && p.families == families
                {
                    agents.insert(id.clone());
                }
            }
            if agents.len() == count {
                agents.clear();
            }
        }
        if !missing.is_empty() {
            shortfalls.insert(key.clone(), missing);
        }
        count > 1 && !agents.is_empty()
    });
    shortfalls
}

/// Prefer an assignment that can reach independent review. Keep every bid
/// for offline work and later permission changes. This rule never promotes
/// a metered route or changes the leading route within a task.
pub fn preserve_reviewers(
    view: &View,
    policy: &Policy,
    local: &str,
    agents: &[(Agent, Capacity)],
    at: u64,
    bids: &mut [Bid],
) {
    if bids.is_empty() {
        return;
    }
    let local_agents = funded_local_agents(agents);
    let reviewers = reviewers(view, policy, local, at, |id| local_agents.contains(id));
    let helpers = prior_helpers(view);
    let mut by_task: BTreeMap<Id, Vec<usize>> = BTreeMap::new();
    for (i, b) in bids.iter().enumerate() {
        by_task.entry(b.task.clone()).or_default().push(i);
    }
    for (task, indices) in by_task {
        let Some(t) = view.tasks.get(&task) else {
            continue;
        };
        let pool = Pool::build(view, policy, t, &reviewers, helpers.get(task.as_str()), at);
        let route = bids[indices[0]].funding.route;
        let mut best = 0;
        let mut other = 0;
        for &i in &indices {
            let b = &mut bids[i];
            let Some(a) = view.agents.get(&b.agent) else {
                continue;
            };
            let path = pool.after(&b.agent, a, policy);
            b.review_path = Some(path);
            if b.funding.route != route {
                other = other.max(b.score);
            } else if path.feasible() {
                best = best.max(b.score);
            }
        }
        // Preserve the existing funding comparison. If the capable alternate
        // would lose to a different route, show the shortfall without reranking.
        if route == Route::Metered || best <= other {
            continue;
        }
        for i in indices {
            let b = &mut bids[i];
            if b.funding.route == route
                && b.score >= best
                && let Some(path) = &mut b.review_path
                && !path.feasible()
            {
                b.score = best - 1;
                path.adjusted = true;
            }
        }
    }
    order(bids);
}
