//! Pure allocation and review decisions. Peers can independently reproduce a
//! bid from a known history. Scores cannot grant permissions or bypass gates.
use kithrail_core::*;
pub mod exploration;
pub mod focus;
mod matching;
pub use matching::{EditEvidence, EditScores, Fit, Rating};
mod review_path;
pub use review_path::{
    ReviewPath, assistance_preferences, funded_local_agents, preserve_reviewers,
    qualified_reviewer, remaining_reviewers, validation_preferences,
};
mod priority;
use priority::bid_urgency;
pub use priority::{DispatchRank, WorkStep, urgency};
use rand::{SeedableRng, rngs::StdRng};
use rand_distr::{Beta, Distribution};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Stats {
    pub attempts: u64,
    pub accepted: u64,
    pub first_pass: u64,
    pub rejected: u64,
    pub reopened: u64,
    pub tokens: u64,
    pub millis: u64,
    pub peak_mib: u64,
    pub disk_mib: u64,
    pub tools: u64,
    pub reviews: u64,
    pub accurate: u64,
    /// Resolved model judgments where rejecting the change was correct.
    /// Guest checks which stopped a review before the model ran are separate.
    #[serde(default)]
    pub defect_reviews: u64,
    #[serde(default)]
    pub false_approvals: u64,
    /// Independently confirmed rejections made by protected guest checks.
    /// These earn credit even though the model never received a prompt.
    #[serde(default)]
    pub confirmed_rejections: u64,
    pub difficulty: u64,
}
impl Stats {
    fn learn(&mut self, a: &Attempt, view: &View, first_pass: bool) {
        let candidate = a.result.as_ref().and_then(|k| view.candidates.get(k));
        if let Some(c) = candidate {
            if c.integrated() {
                if c.reopened {
                    self.reopened += 1
                } else {
                    self.accepted += 1;
                    self.difficulty += u64::from(view.tasks[&a.task].work.needs.difficulty);
                    if first_pass {
                        self.first_pass += 1
                    }
                }
            } else if c.failed_evaluation() {
                self.rejected += 1
            } else {
                return;
            }
        } else if a.failure.is_some() {
            self.rejected += 1
        } else {
            return;
        }
        self.attempts += 1;
        self.tokens = self
            .tokens
            .saturating_add(a.usage.input.saturating_add(a.usage.output));
        self.millis = self.millis.saturating_add(a.usage.millis);
        self.peak_mib = self.peak_mib.max(a.usage.peak_mib);
        self.disk_mib = self.disk_mib.saturating_add(a.usage.disk_mib);
        self.tools = self.tools.saturating_add(u64::from(a.usage.tools));
    }
    pub fn rate(&self) -> f64 {
        (self.accepted as f64 + 1.0) / (self.attempts as f64 + 2.0)
    }
}
#[derive(Debug, Default, Clone, Serialize)]
pub struct Experience {
    pub personal: Stats,
    pub version: Stats,
    pub family: Stats,
    /// Subset of personal work. Reported through Fit, never added to totals.
    #[serde(skip)]
    pub geometry: Stats,
}
impl Experience {
    fn group(&mut self, agent: &Agent, id: &str, key: &str, other: &Agent) -> Option<&mut Stats> {
        if key == id {
            Some(&mut self.personal)
        } else if other.family != agent.family
            || (other.node == agent.node
                && other.provider == agent.provider
                && other.model == agent.model
                && other.generation != agent.generation)
        {
            None
        } else if other.model == agent.model {
            Some(&mut self.version)
        } else {
            Some(&mut self.family)
        }
    }
}

/// The historical record remains intact after an operator leaves. For live
/// recommendations and bids, admit other agents' observations only under
/// the current project grant. Being offline alone does not erase evidence.
pub struct ProjectHistory<'a> {
    view: &'a View,
    sources: Option<BTreeSet<&'a str>>,
}

impl<'a> ProjectHistory<'a> {
    pub fn new(view: &'a View, policy: &Policy, local: &str, at: u64) -> Self {
        let mut sources = BTreeSet::new();
        if policy.project == view.project && policy.epoch == view.epoch {
            for (id, agent) in &view.agents {
                if !view.retired_agents.contains_key(id)
                    && view.spec.allowed_providers.contains(&agent.provider)
                    && view.spec.check_agent_license(agent).is_ok()
                    && policy
                        .execution_grant(&agent.node, at)
                        .is_ok_and(|g| g.trusted || agent.node == local)
                {
                    sources.insert(id.as_str());
                }
            }
        }
        Self {
            view,
            sources: Some(sources),
        }
    }

    fn archive(view: &'a View) -> Self {
        Self {
            view,
            sources: None,
        }
    }

    pub fn experience(&self, agent: &Agent, domain: Option<&str>) -> Experience {
        learn(self, agent, domain)
    }

    pub fn matched_queue(
        &self,
        agents: &[(Agent, Capacity)],
        at: u64,
        slot: u64,
        fit: &Map<Fit>,
    ) -> Vec<Bid> {
        match_history(self, agents, at, slot, fit)
    }
}

/// Full archival totals, including observations from former participants.
pub fn experience(view: &View, agent: &Agent, domain: Option<&str>) -> Experience {
    ProjectHistory::archive(view).experience(agent, domain)
}

fn learn(history: &ProjectHistory<'_>, agent: &Agent, domain: Option<&str>) -> Experience {
    let view = history.view;
    let mut exp = Experience::default();
    let id = agent.id();
    let usable = |source: &str| {
        source == id
            || history
                .sources
                .as_ref()
                .is_none_or(|allowed| allowed.contains(source))
    };
    let relevant = |task: &Id| domain.is_none_or(|s| s == view.tasks[task].work.domain);
    // A second proposal arriving earlier on a different clock is not a
    // correction. Use only actual failures or regressions on this task.
    let corrections: BTreeSet<_> = view
        .attempts
        .values()
        .filter(|a| {
            relevant(&a.task)
                && (a.failure.is_some()
                    || a.result
                        .as_ref()
                        .and_then(|k| view.candidates.get(k))
                        .is_some_and(|c| c.reopened || c.failed_evaluation()))
        })
        .map(|a| &a.task)
        .collect();
    for a in view.attempts.values().filter(|a| relevant(&a.task)) {
        let Some(other) = view.agents.get(&a.agent) else {
            continue;
        };
        if usable(&a.agent)
            && let Some(stats) = exp.group(agent, &id, &a.agent, other)
        {
            stats.learn(a, view, !corrections.contains(&a.task));
        }
        if a.agent == id
            && view
                .tasks
                .get(&a.task)
                .is_some_and(|t| geometry_domain(&t.work.domain))
        {
            exp.geometry.learn(a, view, !corrections.contains(&a.task));
        }
    }
    for c in view.candidates.values().filter(|c| relevant(&c.task)) {
        for (key, vote) in &c.reviews {
            let Some(accurate) = view.review_accuracy(c, key) else {
                continue;
            };
            let Some(other) = view.agents.get(key) else {
                continue;
            };
            if usable(key)
                && let Some(stats) = exp.group(agent, &id, key, other)
            {
                // The runtime terminates a review before prompting on a
                // failed mandatory rerun. Preserve the signed agent credit
                // without training the model's success estimate on that run.
                if vote.reruns.iter().any(|r| !r.passed) {
                    stats.confirmed_rejections += u64::from(accurate);
                    continue;
                }
                stats.reviews += 1;
                // An accurate rejection or an inaccurate approval is an
                // opportunity to detect a defect. Approving a clean change
                // tells us nothing about this particular skill.
                if vote.approve != accurate {
                    stats.defect_reviews += 1;
                    stats.false_approvals += u64::from(vote.approve);
                }
                if accurate {
                    stats.accurate += 1;
                }
            }
        }
    }
    exp
}
/// A node-local billing signal. The replicated claim carries only the score.
/// Budget verification and reservation stay with the credential-bearing node.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Local,
    Included,
    Metered,
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Funding {
    pub route: Route,
    /// Effective scarcity in basis points. Excludes amounts and account IDs.
    pub scarcity: u16,
}
impl Funding {
    pub const LOCAL: Self = Self {
        route: Route::Local,
        scarcity: 0,
    };
    pub fn account(
        available: u64,
        capacity: u64,
        window: Option<(u64, u64)>,
        at: u64,
        metered: bool,
    ) -> Self {
        // Keep calls for later when the observed burn rate would exhaust the
        // pool early. As a known window ends unused calls become cheaper.
        let remaining = (available as f64 / capacity.max(1) as f64).min(1.);
        let time_left = window
            .filter(|(start, end)| *start <= at && at < *end)
            .map(|(start, end)| (end - at) as f64 / (end - start) as f64)
            .unwrap_or(1.);
        let pressure = (time_left - remaining).max(0.);
        let scarcity = (0.6 * pressure + 0.4 * time_left * (1. - remaining)) * 10000.;
        Self {
            route: if metered {
                Route::Metered
            } else {
                Route::Included
            },
            scarcity: scarcity.round() as u16,
        }
    }
    fn penalty(self) -> f64 {
        let scarcity = f64::from(self.scarcity.min(10000)) / 10000.;
        match self.route {
            Route::Local => 0.,
            Route::Included => 0.01 + 0.16 * scarcity,
            // The first call reserves the remainder of the entire hard cap.
            Route::Metered => 0.19 + 0.09 * scarcity,
        }
    }
}
#[derive(Debug, Clone)]
pub struct Capacity {
    pub authorized: bool,
    pub available: bool,
    pub isolated: bool,
    pub funding: Option<Funding>,
    pub architecture: String,
    pub tools: BTreeSet<String>,
    pub cores: u16,
    pub ram_mib: u32,
    pub disk_mib: u32,
    pub gpu: bool,
    pub token_limit: u32,
    pub seconds: u32,
}
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Bid {
    pub agent: Id,
    pub task: Id,
    pub score: u32,
    pub probability: u32,
    pub exploring: bool,
    /// A small preference for reusing an author and preserving the review pool.
    pub continuing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_evidence: Option<EditEvidence>,
    /// Prospective review capacity. This is a planning estimate only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_path: Option<ReviewPath>,
    pub estimated_tokens: u32,
    pub estimated_seconds: u32,
    pub urgency: u64,
    pub funding: Funding,
    pub first_pass: u32,
    pub review_effort: u32,
}

pub fn eligible(cap: &Capacity, agent: &Agent, t: &Task) -> Result<(), &'static str> {
    let n = &t.work.needs;
    if !cap.authorized {
        return Err("project access");
    }
    if !cap.available {
        return Err("node policy");
    }
    if !cap.isolated {
        return Err("isolated guest unavailable");
    }
    if cap.funding.is_none() {
        return Err("allowance");
    }
    if !n.architecture.is_empty() && cap.architecture != n.architecture {
        return Err("architecture");
    }
    if !n.tools.is_subset(&cap.tools) {
        return Err("toolchain");
    }
    if cap.cores < n.cores
        || cap.ram_mib < n.ram_mib
        || cap.disk_mib < n.disk_mib
        || (n.gpu && !cap.gpu)
    {
        return Err("resources");
    }
    if n.context > agent.context || n.tokens > cap.token_limit || n.seconds > cap.seconds {
        return Err("budget");
    }
    if !t.work.can_implement(&agent.capabilities) {
        return Err("capability");
    }
    Ok(())
}
pub fn score(
    view: &View,
    t: &Task,
    agent: &Agent,
    cap: &Capacity,
    at: u64,
    slot: u64,
) -> Result<Bid, &'static str> {
    if view.spec.read_only_checkout() {
        return Err("read-only checkout");
    }
    eligible(cap, agent, t)?;
    let exp = experience(view, agent, Some(&t.work.domain));
    rank(
        t,
        agent,
        cap,
        bid_urgency(view, t, at),
        slot,
        &exp,
        view.recovery(t),
    )
}

fn rank(
    t: &Task,
    agent: &Agent,
    cap: &Capacity,
    urgency: u64,
    slot: u64,
    exp: &Experience,
    recovery: Option<&Attempt>,
) -> Result<Bid, &'static str> {
    let funding = cap.funding.ok_or("allowance")?;
    let stats = &exp.personal;
    let mut alpha = 2.0 + stats.accepted as f64;
    let mut beta = 1.0 + (stats.attempts - stats.accepted + stats.reopened) as f64;
    // A family or a version contributes a bounded prior, never synthetic successes.
    for (s, max) in [(&exp.family, 4u64), (&exp.version, 6u64)] {
        let k = s.attempts.min(max) as f64;
        alpha += k * s.rate();
        beta += k * (1.0 - s.rate());
    }
    let n = &t.work.needs;
    let id = agent.id();
    let exploring = t.work.risk == Risk::Routine && n.difficulty <= 3 && slot % 10 == 9;
    let mut posterior = alpha / (alpha + beta);
    if exploring {
        let seed = blake3::hash(format!("{}:{}:{slot}", t.id, id).as_bytes());
        let mut rng = StdRng::from_seed(*seed.as_bytes());
        posterior = Beta::new(alpha, beta)
            .expect("positive bounded prior")
            .sample(&mut rng);
    }
    let previous = stats.attempts;
    let estimate = |initial: u32, total: u64| -> u32 {
        ((u64::from(initial) * 3).saturating_add(total) / (3 + previous)).clamp(1, u32::MAX as u64)
            as u32
    };
    let tokens = estimate(n.tokens, stats.tokens);
    let seconds = estimate(n.seconds, stats.millis / 1000);
    let first = (stats.first_pass as f64 + 1.) / (previous as f64 + 2.);
    let domain = if agent.capabilities.contains(&t.work.domain) {
        1.
    } else {
        0.5
    };
    let quality = (stats.accurate as f64 + 2.) / (stats.reviews as f64 + 4.);
    let precision = (n.reasoning as f64 + n.precision as f64 + n.verification as f64) / 15.;
    let competence = (stats.difficulty as f64 + 3.) / (stats.accepted as f64 + 1.);
    let burden = (tokens as f64 / cap.token_limit.max(1) as f64).min(1.) * 0.36
        + (seconds as f64 / cap.seconds.max(1) as f64).min(1.) * 0.26
        + f64::from(n.context) / f64::from(agent.context.max(1)) * 0.16
        + f64::from(n.ram_mib) / f64::from(cap.ram_mib.max(1)) * 0.11
        + f64::from(n.disk_mib) / f64::from(cap.disk_mib.max(1)) * 0.11;
    let review_effort = ((1. - first) * 0.6 + (1. - quality) * 0.4) * precision;
    let utility = (0.49 * posterior
        + 0.15 * first
        + 0.14 * domain
        + 0.08 * quality
        + 0.14 * (competence / n.difficulty as f64).min(1.))
        * (1. - burden * 0.3)
        * (1. - precision * (1. - posterior) * 0.14)
        * (1. - review_effort * 0.08)
        * (1. - funding.penalty());
    // Do not give a metered route a spending preference. A fresh
    // contributor can still take over whenever it has a better bid.
    let continuing = recovery.is_some_and(|a| a.agent == id || a.contributors.contains(&id))
        && funding.route != Route::Metered;
    let utility = if continuing { utility * 1.04 } else { utility };
    Ok(Bid {
        agent: id,
        continuing,
        edit_evidence: None,
        review_path: None,
        task: t.id.clone(),
        funding,
        first_pass: (first * 10000.) as u32,
        review_effort: (review_effort * 10000.) as u32,
        score: (1_000_000. * utility.clamp(0., 1.)) as u32,
        probability: (posterior * 10000.) as u32,
        exploring,
        estimated_tokens: tokens,
        estimated_seconds: seconds,
        urgency,
    })
}

/// A rejected attempt and a failed check both consume one retry. An explicit
/// reopen starts a new round without erasing the previous attempt history.
pub fn failures(view: &View, t: &Task) -> usize {
    view.failed_attempts(t)
}
pub fn queue(view: &View, agents: &[(Agent, Capacity)], at: u64, slot: u64) -> Vec<Bid> {
    matched_queue(view, agents, at, slot, &Map::new())
}

/// Group concrete geometry tasks without inferring artistic quality.
pub fn geometry_domain(domain: &str) -> bool {
    matches!(
        domain.to_ascii_lowercase().as_str(),
        "3d" | "mesh"
            | "geometry"
            | "modelling"
            | "modeling"
            | "blender"
            | "3d-modeling"
            | "3d-modelling"
            | "3d-model"
            | "3d-models"
            | "3d-mesh"
            | "3d-art"
    )
}

fn rust_task(work: &Work) -> bool {
    work.domain.eq_ignore_ascii_case("rust")
        || work
            .title
            .split(|c: char| !c.is_alphanumeric() && !matches!(c, '.' | '_' | '-'))
            .any(|word| word.trim_end_matches('.').ends_with(".rs"))
}

/// The dispatcher and dashboard supply the same optional device evidence.
/// Domain outcomes and allocation limits remain primary. The small general
/// prior fades as a worker establishes a record in this particular domain.
pub fn matched_queue(
    view: &View,
    agents: &[(Agent, Capacity)],
    at: u64,
    slot: u64,
    fit: &Map<Fit>,
) -> Vec<Bid> {
    ProjectHistory::archive(view).matched_queue(agents, at, slot, fit)
}

fn match_history(
    history: &ProjectHistory<'_>,
    agents: &[(Agent, Capacity)],
    at: u64,
    slot: u64,
    fit: &Map<Fit>,
) -> Vec<Bid> {
    let view = history.view;
    if view.paused || view.spec.read_only_checkout() {
        return vec![];
    }
    let mut bids = vec![];
    // Every bid in this pass sees the same immutable history. Calculate a
    // prior once per eligible agent and domain, without caching across views.
    let mut profiles = BTreeMap::new();
    let measured_spec = (!view.spec.repos.is_empty() && fit.values().any(|f| f.edits.is_some()))
        .then(|| digest(&view.spec));
    let waiting: BTreeSet<_> = view
        .unanswered()
        .into_iter()
        .filter(|m| {
            m.handoff.is_some()
                && m.time <= at.saturating_add(30)
                && at < m.time.saturating_add(120)
        })
        .filter_map(|m| {
            if let Channel::Assistance(k) = &m.channel {
                Some(k)
            } else {
                None
            }
        })
        .collect();
    for t in view.tasks.values() {
        if waiting.contains(&t.id) {
            continue;
        }
        if !matches!(
            view.state(t, at),
            State::Ready | State::Reopened | State::Suspended | State::Rejected
        ) || view.attempts_used(t) >= ROUND_LIMIT
        {
            continue;
        }
        let urgency = bid_urgency(view, t, at);
        let previous = view.recovery(t);
        // A resumed checkpoint can be an unfinished first edit. Use the
        // correction samples only for a rejected candidate on these inputs.
        let edit_phase = measured_spec
            .as_ref()
            .filter(|_| rust_task(&t.work))
            .and_then(|spec| match previous {
                None => Some(false),
                Some(a) if &a.basis == spec && view.correction(a).is_some() => Some(true),
                Some(_) => None,
            });
        for (index, (a, c)) in agents.iter().enumerate() {
            if !view.spec.allowed_providers.contains(&a.provider)
                || view.spec.check_agent_license(a).is_err()
                || eligible(c, a, t).is_err()
            {
                continue;
            }
            let exp = profiles
                .entry((index, &t.work.domain))
                .or_insert_with(|| history.experience(a, Some(&t.work.domain)));
            if let Ok(mut bid) = rank(t, a, c, urgency, slot, exp, previous) {
                if let Some(rating) = fit.get(&bid.agent) {
                    // Geometry exercises inform only matching 3D work. A
                    // synthetic score cannot turn into a new permission.
                    let geometry = if geometry_domain(&t.work.domain) {
                        f64::from(rating.geometry.score) - 5000.
                    } else {
                        0.
                    };
                    bid.edit_evidence = rating
                        .edits
                        .zip(edit_phase)
                        .and_then(|(scores, phase)| scores.evidence(phase));
                    let edit = bid.edit_evidence.map_or(0., EditEvidence::prior);
                    let bias =
                        (f64::from(rating.implement.score) - 5000. + geometry + edit) / 10000.;
                    let factor = 1. + bias * 0.32 * 4. / (4. + exp.personal.attempts as f64);
                    bid.score = (bid.score as f64 * factor).round().min(1_000_000.) as u32;
                }
                bids.push(bid)
            }
        }
    }
    order(&mut bids);
    bids
}

fn order(bids: &mut [Bid]) {
    bids.sort_by(|a, b| {
        b.urgency
            .cmp(&a.urgency)
            .then(b.score.cmp(&a.score))
            .then(a.task.cmp(&b.task))
            .then(a.agent.cmp(&b.agent))
    });
}
/// Used to decide whether introducing another model can fill a review
/// vacancy. The actual vote still needs a registered, authorized reviewer.
pub fn independent_reviewer(c: &Candidate, id: &str, family: &str) -> bool {
    !c.authors.contains(id)
        && !c.reviews.contains_key(id)
        && (c.risk == Risk::Routine
            || c.reviews.len() < 2
            || c.reviews.values().any(|r| r.family != family))
}

pub fn can_review(c: &Candidate, a: &Agent) -> bool {
    a.capabilities.contains("review") && independent_reviewer(c, &a.id(), &a.family)
}

#[cfg(test)]
mod tests {
    use super::*;
    mod exploration_budget;
    mod history;
    mod paths;
    fn fixtures() -> (Agent, Capacity, Task) {
        let a = Agent {
            generation: None,
            weight_license: None,
            node: "a".repeat(64),
            provider: "local".into(),
            model: "test".into(),
            family: "A".into(),
            context: 8192,
            profile: Profile {
                personality: None,
                name: kithrail_core::id(),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
            capabilities: ["implement".into()].into(),
        };
        let cap = Capacity {
            authorized: true,
            available: true,
            isolated: true,
            funding: Some(Funding::LOCAL),
            architecture: "aarch64".into(),
            tools: BTreeSet::new(),
            cores: 2,
            ram_mib: 2048,
            disk_mib: 2048,
            gpu: false,
            token_limit: 4096,
            seconds: 500,
        };
        let work = Work {
            key: "one".into(),
            title: "Feature".into(),
            criteria: vec!["Test it".into()],
            domain: "rust".into(),
            depends: vec![],
            risk: Risk::Routine,
            needs: Needs::default(),
        };
        let t = Task {
            id: "t".into(),
            objective: "o".into(),
            priority: Priority::Directed,
            revision: 1,
            created: 10,
            work,
            round: 0,
            accepted: None,
            question: None,
            cancelled: false,
        };
        (a, cap, t)
    }
    #[test]
    fn permission_names_cannot_authorize_development() {
        let (mut agent, cap, mut task) = fixtures();
        for role in [
            "review", "assist", "plan", "classify", "discover", "visual", "draft", "publish",
            "validate",
        ] {
            agent.capabilities = [role.into()].into();
            task.work.domain = role.into();
            assert_eq!(eligible(&cap, &agent, &task), Err("capability"));
        }
    }
    #[test]
    fn read_only_checkouts_decline_edits_but_documents_and_mixed_projects_bid() {
        let (agent, capacity, task) = fixtures();
        let agents = [(agent, capacity)];
        let mut view = View {
            spec: ProjectSpec::observe("Test", "Plan across two repositories"),
            ..Default::default()
        };
        view.tasks.insert(task.id.clone(), task.clone());
        view.objectives.insert(
            task.objective.clone(),
            Objective {
                id: task.objective.clone(),
                title: task.work.title.clone(),
                priority: task.priority,
                revision: task.revision,
                created: task.created,
                planned: true,
            },
        );
        assert_eq!(queue(&view, &agents, 200, 0).len(), 1);
        for name in ["library", "consumer"] {
            view.spec.repos.push(Repository {
                name: name.into(),
                remote: format!("local/{name}"),
                branch: "main".into(),
                revision: "1".repeat(40),
                inputs: vec!["src".into()],
                writable: vec![],
                excluded: vec![],
                generated: vec!["generated".into()],
            });
            assert!(queue(&view, &agents, 200, 0).is_empty());
            assert_eq!(
                score(&view, &task, &agents[0].0, &agents[0].1, 200, 0),
                Err("read-only checkout")
            );
        }
        view.spec.repos[1].writable.push("src".into());
        assert_eq!(queue(&view, &agents, 200, 0).len(), 1);
    }

    #[test]
    fn specialties_affect_selection_without_becoming_permissions() {
        let (first, capacity, task) = fixtures();
        let second = Agent {
            model: "second".into(),
            ..first.clone()
        };
        let mut view = View {
            spec: ProjectSpec::observe("Test", "Choose a worker"),
            ..Default::default()
        };
        view.tasks.insert(task.id.clone(), task.clone());
        view.objectives.insert(
            task.objective.clone(),
            Objective {
                id: task.objective.clone(),
                title: task.work.title.clone(),
                priority: task.priority,
                revision: task.revision,
                created: task.created,
                planned: true,
            },
        );
        let mut fit = Map::new();
        let mut stronger = Fit::default();
        stronger.implement.validated(6, 0);
        let mut other = Fit::default();
        other.implement.validated(0, 6);
        fit.insert(first.id(), stronger);
        fit.insert(second.id(), other);
        let mut agents = vec![
            (first.clone(), capacity.clone()),
            (second.clone(), capacity),
        ];
        let bids = matched_queue(&view, &agents, 200, 0, &fit);
        assert_eq!(bids.len(), 2);
        assert_eq!(bids[0].agent, first.id());
        assert!(bids[0].score > bids[1].score);
        agents[0].1.available = false;
        let bids = matched_queue(&view, &agents, 200, 0, &fit);
        assert_eq!(bids.len(), 1);
        assert_eq!(bids[0].agent, second.id());
        agents[0].1.available = true;
        agents[0].1.authorized = false;
        agents[1].1.funding = None;
        assert!(matched_queue(&view, &agents, 200, 0, &fit).is_empty());
    }

    #[test]
    fn bids_age_from_the_current_request_even_when_planning_was_delayed() {
        let (agent, capacity, mut task) = fixtures();
        let mut view = View {
            spec: ProjectSpec::observe("Timetable", "Schedule trains"),
            ..Default::default()
        };
        task.created = 5000;
        let mut objective = Objective {
            id: task.objective.clone(),
            title: "Specify a route".into(),
            priority: task.priority,
            revision: task.revision,
            created: 1,
            planned: true,
        };
        let urgency_at = |v: &View| score(v, &task, &agent, &capacity, 5000, 0).unwrap().urgency;
        let base = urgency_at(&view);
        view.objectives
            .insert(objective.id.clone(), objective.clone());
        assert_eq!(urgency_at(&view), base + 4999);
        view.tasks.insert(task.id.clone(), task.clone());
        let bids = queue(&view, &[(agent.clone(), capacity.clone())], 5000, 0);
        assert_eq!(bids[0].urgency, urgency_at(&view));
        objective.revision += 1;
        view.objectives.insert(objective.id.clone(), objective);
        assert_eq!(urgency_at(&view), base);
        assert!(queue(&view, &[(agent, capacity)], 5000, 0).is_empty());
    }

    #[test]
    fn bounded_exploration_and_eligibility() {
        let (a, mut cap, mut t) = fixtures();
        let v = View::default();
        let bids = (0..100)
            .map(|i| score(&v, &t, &a, &cap, 70, i).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(bids.iter().filter(|b| b.exploring).count(), 10);
        assert_eq!(bids[9], score(&v, &t, &a, &cap, 70, 9).unwrap());
        t.work.risk = Risk::High;
        assert!(!score(&v, &t, &a, &cap, 70, 9).unwrap().exploring);
        cap.funding = None;
        assert!(score(&v, &t, &a, &cap, 70, 1).is_err());
        cap.funding = Some(Funding::LOCAL);
        cap.isolated = false;
        assert!(score(&v, &t, &a, &cap, 70, 1).is_err());
        cap.isolated = true;
        t.work.needs.architecture = "x86_64".into();
        assert_eq!(eligible(&cap, &a, &t), Err("architecture"));
    }
    #[test]
    fn account_pressure_is_local_and_never_overrides_grants() {
        let (a, mut cap, t) = fixtures();
        let v = View::default();
        let bid = |c: &Capacity| score(&v, &t, &a, c, 70, 1).unwrap();
        let local = bid(&cap);
        cap.funding = Some(Funding::account(10, 100, Some((10, 110)), 109, false));
        let late = bid(&cap);
        cap.funding = Some(Funding::account(10, 100, Some((10, 110)), 20, false));
        let early = bid(&cap);
        cap.funding = Some(Funding::account(10, 100, None, 20, false));
        let uncertain = bid(&cap);
        cap.funding = Some(Funding::account(100, 100, None, 20, true));
        let paid = bid(&cap);
        assert!(
            local.score > late.score
                && late.score > early.score
                && early.score > uncertain.score
                && uncertain.score > paid.score
        );
        assert_eq!(early.probability, paid.probability);
        assert_eq!(Funding::account(0, 0, None, 0, false).scarcity, 10000);
        cap.authorized = false;
        assert_eq!(eligible(&cap, &a, &t), Err("project access"));
    }
    #[test]
    fn graph_rejects_cycles_and_missing_dependencies() {
        let (_, _, t) = fixtures();
        let mut one = t.work;
        let mut two = one.clone();
        two.title = "Test a new piece".into();
        two.key = "two".into();
        two.depends = vec!["one".into()];
        assert!(check_plan(&[two.clone(), one.clone()]).is_ok());
        assert!(check_plan(&[two.clone()]).is_err());
        one.depends = vec!["two".into()];
        assert!(check_plan(&[one, two]).is_err());
    }
}
