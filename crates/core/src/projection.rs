use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Objective {
    pub id: Id,
    pub title: String,
    pub priority: Priority,
    pub revision: u32,
    pub created: u64,
    pub planned: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Proposed,
    Ready,
    Claimed,
    Running,
    Validation,
    Review,
    Integration,
    Completed,
    Blocked,
    Suspended,
    Rejected,
    Superseded,
    Reopened,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: Id,
    pub objective: Id,
    pub revision: u32,
    pub work: Work,
    pub priority: Priority,
    pub created: u64,
    pub round: u32,
    pub accepted: Option<Id>,
    pub question: Option<String>,
    pub cancelled: bool,
}
impl Task {
    pub fn basis(&self, spec: &ProjectSpec) -> WorkBasis {
        WorkBasis {
            spec: digest(spec),
            work: digest(&("work/v1", &self.id, self.round, &self.work)),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt {
    #[serde(default)]
    pub basis: Id,
    pub id: Id,
    pub task: Id,
    pub agent: Id,
    pub score: u32,
    pub until: u64,
    pub round: u32,
    pub started: bool,
    pub epoch: u64,
    #[serde(default)]
    pub updated: u64,
    #[serde(default)]
    pub contributors: BTreeSet<Id>,
    /// A newly pinned draft or reopened proposal has a different encoding
    /// from its source. Conversion alone is not progress by the new agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_draft: Option<Id>,
    pub checkpoint: Option<String>,
    pub artifact: Option<Id>,
    pub suspended: bool,
    pub failure: Option<String>,
    pub result: Option<Id>,
    pub usage: Usage,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vote {
    pub reviewer: Id,
    pub family: String,
    pub weight: u32,
    pub approve: bool,
    pub blocking: bool,
    pub evidence: String,
    #[serde(default)]
    pub visual: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reruns: Vec<Finding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Suggestion>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualReview {
    pub author: Id,
    pub proofs: BTreeSet<Id>,
    pub approve: bool,
    pub evidence: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebased_from: Option<Id>,
    /// Freeze applicability on submission so later publications, corrections
    /// and objective revisions cannot reinterpret historical check results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<Target>,
    pub id: Id,
    pub attempt: Id,
    pub task: Id,
    pub round: u32,
    pub spec: Id,
    pub epoch: u64,
    pub artifact: Id,
    pub changes: BTreeSet<Id>,
    pub authors: BTreeSet<Id>,
    pub risk: Risk,
    pub created: u64,
    pub checks: Vec<Finding>,
    pub validator: Option<Id>,
    pub weights: Map<u32>,
    pub reviews: Map<Vote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual: Option<VisualReview>,
    pub permit: bool,
    pub staged: Map<Stage>,
    pub receipts: Vec<Receipt>,
    #[serde(default)]
    pub adopted: Vec<ExternalCommit>,
    pub published: bool,
    pub reopened: bool,
    /// A prerequisite changed. Preserve publication receipts without attributing
    /// the original regression to the dependent author or reviewers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalidated_by: Option<Id>,
    /// Publisher's signed comparison, separate from guest tests and votes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeated_ci: Option<Id>,
    /// The signed closure selected this correction. A later offline bid
    /// cannot displace it while it remains approved in this exact round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_correction: Option<Id>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    Stale,
    Tests,
    Failed,
    Review,
    Visual,
    Rejected,
    Permission,
    Approved,
    Published,
    Adopted,
}

pub const REVIEW_EVIDENCE_BYTES: usize = 8192;

pub fn review_evidence(work: &Work, reason: &str) -> bool {
    let normalize = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let text = normalize(reason);
    text.chars().count() >= 16
        && reason.len() <= REVIEW_EVIDENCE_BYTES
        && crate::substantive(reason)
        && std::iter::once(&work.title)
            .chain(&work.criteria)
            .all(|claim| normalize(claim) != text)
}
impl Candidate {
    /// Higher-risk checks must run away from every contributing device.
    /// The caller also verifies a current trusted execution grant.
    pub fn allows_validation_on(&self, agents: &Map<Agent>, node: &str) -> bool {
        self.risk == Risk::Routine
            || !self.authors.is_empty()
                && self
                    .authors
                    .iter()
                    .all(|id| agents.get(id).is_some_and(|a| a.node != node))
    }
    /// Public pilots require a distinct attested operator for each technical
    /// seat, including the validator. Ordinary teams retain agent-level review.
    pub fn independent(&self, policy: &Policy, agents: &Map<Agent>, node: &str) -> bool {
        let Some(roster) = &policy.public_reviews else {
            return true;
        };
        let Some(group) = roster.operators.get(node) else {
            return false;
        };
        let separate = |other: &str| roster.operators.get(other).is_some_and(|g| g != group);
        !roster.excluded.contains(group)
            && self.validator.as_deref().is_none_or(separate)
            && self
                .authors
                .iter()
                .chain(self.reviews.keys())
                .all(|id| agents.get(id).is_some_and(|agent| separate(&agent.node)))
    }
    pub fn integrated(&self) -> bool {
        self.published || !self.adopted.is_empty()
    }
    /// An accepted change may be committed by a maintainer outside Kithrail
    /// or published by the delegated GitHub App. Both carry exact bases.
    pub fn integration_revisions(&self) -> Result<Vec<(&str, &str, &str)>> {
        let valid = |id: &str| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit());
        ensure!(
            !self.changes.is_empty() && self.integrated(),
            "no integrated repository change"
        );
        let chain: Vec<_> = if self.published {
            ensure!(self.adopted.is_empty(), "ambiguous integration record");
            self.receipts
                .iter()
                .map(|r| (r.repo.as_str(), r.base.as_str(), r.merge.as_str()))
                .collect()
        } else {
            ensure!(
                self.receipts.is_empty()
                    && self.staged.is_empty()
                    && self.adopted.iter().all(|r| valid(&r.tree)),
                "ambiguous or incomplete external commit"
            );
            self.adopted
                .iter()
                .map(|r| (r.repo.as_str(), r.base.as_str(), r.commit.as_str()))
                .collect()
        };
        let mut seen = BTreeSet::new();
        ensure!(
            chain.len() == self.changes.len()
                && chain.iter().all(|&(name, base, head)| seen.insert(name)
                    && self.changes.contains(name)
                    && valid(base)
                    && valid(head)
                    && base != head),
            "invalid integration scope"
        );
        Ok(chain)
    }
    /// Include each independent rerun with its expected author. The first
    /// validation is recorded by the project's validator without a reviewer.
    pub fn findings(&self) -> impl Iterator<Item = (&Finding, Option<&Id>)> {
        let initial = self.checks.iter().map(|f| (f, None));
        let independent = self
            .reviews
            .values()
            .flat_map(|vote| vote.reruns.iter().map(move |f| (f, Some(&vote.reviewer))));
        initial.chain(independent)
    }
    pub fn visual_proofs(&self, spec: &ProjectSpec) -> BTreeSet<Id> {
        let names: BTreeSet<_> = spec
            .checks
            .iter()
            .filter(|c| c.visual)
            .map(|c| &c.name)
            .collect();
        self.checks
            .iter()
            .chain(self.reviews.values().flat_map(|v| &v.reruns))
            .filter(|f| names.contains(&f.check))
            .map(|f| f.proof.clone())
            .collect()
    }
    /// A recorded failure still informs estimates after a revision or policy
    /// change. It confers no authority to continue, retry or publish work.
    /// Stale or incomplete evidence alone never counts as a failed attempt.
    pub fn failed_evaluation(&self) -> bool {
        self.repeated_ci.is_some()
            || self.checks.iter().any(|f| !f.passed)
            || self.review_gate() == Some(Gate::Rejected)
            || self.visual.as_ref().is_some_and(|v| !v.approve)
    }

    /// None means the votes are sufficient. The full gate separately checks
    /// scope, tests, visual evidence, explicit authorization and receipts.
    fn review_gate(&self) -> Option<Gate> {
        if self
            .reviews
            .values()
            .any(|v| v.blocking || (self.risk != Risk::Routine && !v.approve))
        {
            return Some(Gate::Rejected);
        }
        let count = self.reviews.len();
        let approvals = self.reviews.values().filter(|v| v.approve).count();
        if self.risk == Risk::Routine {
            if count < 2 || (count == 2 && approvals == 1) {
                return Some(Gate::Review);
            }
            let total = self.reviews.values().map(|v| v.weight).sum::<u32>();
            let yes = self
                .reviews
                .values()
                .filter(|v| v.approve)
                .map(|v| v.weight)
                .sum::<u32>();
            if approvals < 2 || 3 * yes < 2 * total {
                return Some(Gate::Rejected);
            }
        } else {
            let families: BTreeSet<_> = self.reviews.values().map(|v| v.family.as_str()).collect();
            if count < 3 || families.len() < 2 {
                return Some(Gate::Review);
            }
        }
        None
    }
    /// The first two routine reviewers are independent. A split is the only
    /// reason to assign a third. A blocking finding ends the review at once.
    pub fn reviews_needed(&self) -> usize {
        if self.review_gate() != Some(Gate::Review) {
            return 0;
        }
        let count = self.reviews.len();
        let target = if self.risk != Risk::Routine || count == 2 {
            3usize
        } else {
            2
        };
        // Concurrent reviewers may all belong to one family. Keep a slot
        // open for the missing independent family after reconciliation.
        target.saturating_sub(count).max(1)
    }

    pub fn gate(&self, epoch: u64, spec: &ProjectSpec) -> Gate {
        if self.reopened || self.invalidated_by.is_some() {
            return Gate::Stale;
        }
        if self.published {
            return Gate::Published;
        }
        if !self.adopted.is_empty() {
            return Gate::Adopted;
        }
        if self.epoch != epoch || self.spec != digest(spec) {
            return Gate::Stale;
        }
        if self.repeated_ci.is_some() {
            return Gate::Rejected;
        }
        if self.checks.iter().any(|v| !v.passed) {
            return Gate::Failed;
        }
        if self.validator.is_none()
            || self.checks.is_empty()
            || spec
                .checks
                .iter()
                .any(|c| !self.checks.iter().any(|v| v.check == c.name && v.passed))
        {
            return Gate::Tests;
        }
        if let Some(gate) = self.review_gate() {
            return gate;
        }
        if spec.checks.iter().any(|c| c.visual)
            && self.reviews.values().any(|v| v.approve && !v.visual)
        {
            // A text-only review can verify source and execution, but cannot
            // attest to rendered pixels. Require a signed, scoped inspection.
            match &self.visual {
                Some(v) if v.proofs == self.visual_proofs(spec) => {
                    if !v.approve {
                        return Gate::Rejected;
                    }
                }
                _ => return Gate::Visual,
            }
        }
        if self.risk == Risk::Reserved && !self.permit {
            return Gate::Permission;
        }
        Gate::Approved
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: Id,
    pub time: u64,
    pub author: Id,
    pub channel: Channel,
    pub agent: Option<Id>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Id>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub announcement: bool,
}
/// Set only by replay of an authorized Opportunity. A note, shared phrase
/// or low priority alone cannot make a request look agent-initiated.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintenanceSource {
    pub agent: Id,
    pub note: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewal: Option<RenewalOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_delivery: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct View {
    pub project: Id,
    pub spec: ProjectSpec,
    pub epoch: u64,
    pub paused: bool,
    #[serde(default)]
    pub project_paused: bool,
    #[serde(default)]
    pub organization_paused: bool,
    /// Last accepted control event in each scope. Repeating a pause starts
    /// a new delivery round even when the effective flag is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_control: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_control: Option<Id>,
    pub snapshot: Option<Snapshot>,
    /// Accepted, repository-changing publications after the last explicit
    /// specification edit. A signed snapshot may precede some of these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publication_order: Vec<Id>,
    /// Signed failure event and its typed evidence for the current hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication_failure: Option<(Id, FailedPublication)>,
    /// Candidate to signed closure event. Leave the original stages intact.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub closed_publications: Map<Id>,
    pub objectives: Map<Objective>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intake: Option<Intake>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub origins: Map<Origin>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub maintenance: Map<MaintenanceSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewals: Option<RenewalWindow>,
    /// Dismissed source IDs stay known across restarts, re-enrollment and
    /// peer reconciliation. A direct revision explicitly returns one to work.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub dismissed: BTreeSet<Id>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub goals: Map<crate::Goal>,
    /// IDs in signed replay order. No wall clock determines the next draft.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuations: Vec<Id>,
    /// Most recent recoverable attempt per persistent task, in event order.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub recovery_points: Map<Id>,
    /// Optional draft visible to the initial replacement claim. A subsequent
    /// renewal or edit on the original peer cannot change this attribution.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub claim_drafts: Map<Attempt>,
    pub tasks: Map<Task>,
    pub agents: Map<Agent>,
    /// A retired identity stays addressable for historical evidence.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub retired_agents: Map<Id>,
    pub attempts: Map<Attempt>,
    pub candidates: Map<Candidate>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub reproductions: Map<crate::Reproduction>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub trials: Map<crate::TrialEntry>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub evaluation_panels: Map<crate::EvaluationPanel>,
    pub messages: Vec<Message>,
    pub knowledge: Map<Note>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_order: Vec<Id>,
    pub conflicts: Map<String>,
}
pub fn task_id(objective: &str, revision: u32, key: &str) -> Id {
    format!("{objective}/{revision}/{key}")
}
pub fn candidate_id(
    attempt: &str,
    artifact: &str,
    task: &Task,
    spec: &ProjectSpec,
    policy: &str,
) -> Id {
    digest(&(
        "candidate/v1",
        attempt,
        artifact,
        &task.id,
        &task.work.criteria,
        task.round,
        spec,
        policy,
    ))
}

fn title_terms(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() > 1)
        .map(str::to_lowercase)
        .filter(|s| {
            !matches!(
                s.as_str(),
                "the" | "and" | "for" | "to" | "in" | "an" | "of" | "on" | "with"
            )
        })
        .collect()
}
fn similar_title(left: &BTreeSet<String>, right: &str) -> bool {
    let terms = title_terms(right);
    left == &terms
        || (left.len() >= 3
            && terms.len() >= 3
            && 5 * left.intersection(&terms).count() >= 4 * left.len().max(terms.len()))
}

/// Derived for display and context selection. Never included in signed notes.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(tag = "status", content = "reason", rename_all = "snake_case")]
pub enum DecisionLimit {
    Historical(&'static str),
    Provisional,
}

impl View {
    /// Keep outdated reasoning searchable for the audit trail, but do not use
    /// it as current context. Status is derived from signed records on replay.
    pub fn decision_limit(&self, note: &Note) -> Option<DecisionLimit> {
        use DecisionLimit::*;
        let mut provisional = false;
        for id in &note.links {
            if let Some(run) = self.reproductions.values().find(|run| run.event == *id)
                && run
                    .findings
                    .iter()
                    .any(|f| note.evidence.contains(&f.observation.proof) && !f.credited())
            {
                return Some(Historical(
                    "The linked reproduction is disputed, duplicated or unconfirmed",
                ));
            }
            if self.conflicts.contains_key(id) {
                return Some(Historical("A competing change superseded this decision"));
            }
            if let Some(candidate) = self.candidates.get(id) {
                if candidate.reopened {
                    return Some(Historical("The accepted change was reopened"));
                }
                if candidate.invalidated_by.is_some() {
                    return Some(Historical("A dependency was reopened"));
                }
                if !candidate.integrated() {
                    match candidate.gate(self.epoch, &self.spec) {
                        Gate::Failed | Gate::Rejected => {
                            return Some(Historical(
                                "The candidate did not pass review or validation",
                            ));
                        }
                        Gate::Stale => return Some(Historical("The candidate is out of date")),
                        _ => provisional = true,
                    }
                }
            }
            if let Some(task) = self.tasks.get(id) {
                if task.cancelled {
                    return Some(Historical("A linked task was cancelled"));
                }
                if self
                    .objectives
                    .get(&task.objective)
                    .is_some_and(|o| o.revision != task.revision)
                {
                    return Some(Historical("The objective was revised"));
                }
            }
        }
        provisional.then_some(Provisional)
    }

    /// Recover a previously approved input specification using only the
    /// continuous chain of signed publisher receipts. Never cross an edit
    /// of the project grants or an out-of-band change to a repository.
    pub fn publication_path(&self, origin: &str) -> Result<(ProjectSpec, Vec<&Candidate>)> {
        let mut base = self.spec.clone();
        let mut path = Vec::new();
        if digest(&base) == origin {
            return Ok((base, path));
        }
        for id in self.publication_order.iter().rev() {
            let c = self.candidates.get(id).context("missing publication")?;
            for (name, previous, next) in c.integration_revisions()? {
                let r = base
                    .repos
                    .iter_mut()
                    .find(|r| r.name == name)
                    .context("unexpected publication repository")?;
                ensure!(next == r.revision, "discontinuous publication");
                r.revision = previous.to_owned();
            }
            ensure!(
                digest(&base) == c.spec,
                "publication changed project permissions"
            );
            path.push(c);
            if c.spec == origin {
                path.reverse();
                return Ok((base, path));
            }
        }
        anyhow::bail!("no verified publication path from these inputs")
    }
    /// Trace a previously approved routine change across a continuous sequence
    /// of unrelated integrations. This only identifies source material. The
    /// new candidate will start with no evidence, approvals or publication state.
    pub fn rebase_source(
        &self,
        id: &str,
        task: &Task,
        agent: &str,
        target: &str,
    ) -> Result<(&Candidate, ProjectSpec)> {
        let c = self
            .candidates
            .get(id)
            .context("unknown previous candidate")?;
        let base = self.rebase_inputs(c, &task.id, task.round, agent, target)?;
        Ok((c, base))
    }
    fn rebase_inputs(
        &self,
        c: &Candidate,
        task: &str,
        round: u32,
        agent: &str,
        target: &str,
    ) -> Result<ProjectSpec> {
        ensure!(
            c.task == task
                && c.round == round
                && c.epoch == self.epoch
                && c.risk == Risk::Routine
                && self
                    .attempts
                    .get(&c.attempt)
                    .is_some_and(|a| a.agent == agent)
                && !c.changes.is_empty()
                && c.staged.is_empty()
                && !c.integrated()
                && c.spec != target,
            "unrelated or ineligible previous candidate"
        );
        let (base, path) = self.publication_path(&c.spec)?;
        let count = if digest(&self.spec) == target {
            path.len()
        } else {
            path.iter()
                .position(|p| p.spec == target)
                .context("unverified target revision")?
        };
        ensure!(
            count > 0
                && path[..count]
                    .iter()
                    .all(|p| !p.reopened && p.invalidated_by.is_none())
                && c.gate(self.epoch, &base) == Gate::Approved,
            "unverified previous work or intervening regression"
        );
        Ok(base)
    }
    pub(crate) fn similar_work(&self, title: &str) -> bool {
        let terms = title_terms(title);
        terms.is_empty()
            || self
                .objectives
                .values()
                .any(|o| similar_title(&terms, o.title.lines().next().unwrap_or_default()))
            || self
                .tasks
                .values()
                .any(|t| similar_title(&terms, &t.work.title))
    }

    pub fn state(&self, t: &Task, at: u64) -> State {
        if self
            .objectives
            .get(&t.objective)
            .is_none_or(|o| o.revision != t.revision)
        {
            return State::Superseded;
        }
        if t.cancelled {
            return State::Cancelled;
        }
        if t.accepted.is_some() {
            return State::Completed;
        }
        if t.question.is_some()
            || self.goal_problem(&self.objectives[&t.objective]).is_some()
            || t.work
                .depends
                .iter()
                .any(|id| self.tasks.get(id).is_none_or(|d| d.accepted.is_none()))
        {
            return State::Blocked;
        }
        if self.winner(&t.id).is_some() {
            return State::Integration;
        }
        let mut waiting = false;
        let mut rejected = false;
        for c in self
            .candidates
            .values()
            .filter(|c| c.task == t.id && c.round == t.round)
        {
            match c.gate(self.epoch, &self.spec) {
                Gate::Review | Gate::Visual | Gate::Permission => return State::Review,
                Gate::Tests => waiting = true,
                Gate::Failed | Gate::Rejected => rejected = true,
                _ => {}
            }
        }
        if waiting {
            return State::Validation;
        }
        if let Some(a) = self.active(&t.id, at) {
            return if a.started {
                State::Running
            } else {
                State::Claimed
            };
        }
        if rejected && self.recovery(t).is_some_and(|a| a.result.is_some()) {
            return State::Rejected;
        }
        if self
            .attempts
            .values()
            .any(|a| a.task == t.id && a.round == t.round && a.suspended)
        {
            return State::Suspended;
        }
        if rejected {
            return State::Rejected;
        }
        if t.round > 0 {
            return State::Reopened;
        }
        State::Ready
    }

    pub fn active(&self, task: &str, at: u64) -> Option<&Attempt> {
        let t = self.tasks.get(task)?;
        self.attempts
            .values()
            .filter(|a| {
                a.task == task
                    && a.epoch == self.epoch
                    && a.round == t.round
                    && a.until > at
                    && !a.suspended
                    && a.result.is_none()
                    && a.failure.is_none()
                    && (a.basis.is_empty() || a.basis == digest(&self.spec))
            })
            .max_by_key(|a| (a.started, a.score, std::cmp::Reverse(&a.id)))
    }
    /// A publisher outage may leave an open PR or a partially merged set.
    /// Keep the project on that candidate until delivery, a signed closure
    /// after failed CI, or reconciliation in a new project revision.
    pub fn publishing(&self) -> Option<&Candidate> {
        if self.spec.repos.is_empty() {
            return None;
        }
        let spec = digest(&self.spec);
        self.candidates
            .values()
            .filter(|c| {
                c.spec == spec
                    && !c.integrated()
                    && !c.staged.is_empty()
                    && !self.closed_publications.contains_key(&c.id)
            })
            .min_by_key(|c| {
                (
                    !c.staged.values().any(|s| s.merge.is_some()),
                    c.created,
                    &c.id,
                )
            })
    }
    fn failed_stage(&self, p: &Policy, at: u64, failure: &FailedPublication) -> Result<&Candidate> {
        let publisher = p.grant(&p.publisher, at)?;
        let old = self.publishing().context("no publication to reconcile")?;
        ensure!(
            !self.paused
                && self.spec.publish
                && p.allow_publish
                && p.project == self.project
                && p.epoch == self.epoch
                && publisher.maintain()
                && publisher.trusted
                && old.epoch == self.epoch
                && old.id == failure.candidate
                && failure.app_id > 0
                && failure.run_id > 0
                && valid_hash(&failure.enrollment)
                && failure.journal == digest(&old.staged)
                && old.staged.contains_key(&failure.repo)
                && old.changes.len() == old.staged.len()
                && old
                    .changes
                    .iter()
                    .all(|name| old.staged.get(name).is_some_and(|s| s.merge.is_none())),
            "stale, incomplete or partially merged publication"
        );
        Ok(old)
    }

    /// Only the first round after an attested remote failure inherits the
    /// prior file comparison. A generic reopen or changed inputs do not.
    pub fn ci_source(&self, task: &Task) -> Option<&Candidate> {
        let (_, failure) = self.publication_failure.as_ref()?;
        let old = self.candidates.get(&failure.candidate)?;
        (old.task == task.id
            && old.round.checked_add(1) == Some(task.round)
            && old.epoch == self.epoch
            && old.invalidated_by.as_ref() == Some(&task.id)
            && self
                .live_task(&task.id)
                .is_ok_and(|current| current.round == task.round)
            && self.publishing().is_some_and(|c| c.id == old.id))
        .then_some(old)
    }

    /// The only cross-round draft handoff. Recheck the signed publisher's
    /// authority and *all* original stages before exposing source. The same
    /// predicate applies again when the new worker signs its checkpoint.
    pub fn ci_draft(&self, task: &Task, p: &Policy, at: u64) -> Option<&Candidate> {
        let source = self.ci_source(task)?;
        let (_, proof) = self.publication_failure.as_ref()?;
        let old = self.attempts.get(&source.attempt)?;
        (self.tasks[&task.id].question.is_none()
            && old.task == task.id
            && old.round == source.round
            && old.epoch == self.epoch
            && old.basis == source.spec
            && old.result.as_ref() == Some(&source.id)
            && self.failed_stage(p, at, proof).is_ok())
        .then_some(source)
    }

    /// Validate the provenance of a *previously* rebased failed publication.
    /// ReopenAfterCheck invalidates both candidates in the same round. Check
    /// the ancestor as it stood immediately before that invalidation, but
    /// return the original stale record. No current approval is granted.
    pub fn ci_rebase_origin(
        &self,
        failed: &Candidate,
        policy: &Policy,
        at: u64,
    ) -> Result<(&Candidate, ProjectSpec)> {
        let task = self
            .tasks
            .get(&failed.task)
            .context("unknown failed task")?;
        let source = self
            .ci_draft(task, policy, at)
            .context("no eligible failed CI source")?;
        ensure!(digest(source) == digest(failed), "failed CI source changed");
        let key = source
            .rebased_from
            .as_ref()
            .context("not a rebased publication")?;
        let previous = self.candidates.get(key).context("unknown rebase origin")?;
        let attempt = self
            .attempts
            .get(&previous.attempt)
            .context("unknown original attempt")?;
        ensure!(
            previous.id == *key
                && previous.invalidated_by.as_ref() == Some(&task.id)
                && previous.changes == source.changes
                && attempt.result.as_ref() == Some(key)
                && attempt.task == task.id
                && attempt.round == source.round
                && attempt.basis == previous.spec
                && attempt.epoch == self.epoch,
            "unrelated historical rebase"
        );
        let mut before = previous.clone();
        before.invalidated_by = None;
        let base = self.rebase_inputs(
            &before,
            &task.id,
            source.round,
            &self.attempts[&source.attempt].agent,
            &source.spec,
        )?;
        Ok((previous, base))
    }

    /// Both the receipt watcher and signed replay require a fresh winning
    /// candidate in the immediately following round of this same task.
    pub fn approved_correction(&self, p: &Policy, at: u64) -> Result<&Candidate> {
        let (_, failure) = self
            .publication_failure
            .as_ref()
            .context("no signed CI failure")?;
        let old = self.failed_stage(p, at, failure)?;
        let task = self.tasks.get(&old.task).context("missing original task")?;
        let fresh = self
            .winner(&old.task)
            .context("waiting for approved correction")?;
        ensure!(
            self.state(task, at) == State::Integration
                && self.ci_source(task).is_some()
                && fresh.artifact != old.artifact
                && fresh.staged.is_empty()
                && !fresh.changes.is_empty()
                && !fresh.integrated(),
            "correction is no longer current"
        );
        for candidate in [old, fresh] {
            let validator = candidate
                .validator
                .as_deref()
                .context("no signed validation")?;
            ensure!(p.grant(validator, at)?.trusted, "validator grant expired");
            for id in candidate.reviews.keys() {
                let reviewer = self.agents.get(id).context("unknown reviewer")?;
                ensure!(
                    p.grant(&reviewer.node, at)?.trusted,
                    "reviewer grant expired"
                );
            }
        }
        Ok(fresh)
    }

    pub fn publisher_state(&self, policy: &Policy) -> Id {
        digest(&(
            "publication authority/v1",
            policy,
            &self.spec,
            self.paused,
            self.publishing().map(|c| (&c.id, &c.staged)),
        ))
    }

    pub fn winner(&self, task: &str) -> Option<&Candidate> {
        let t = self.tasks.get(task)?;
        if self.goals.contains_key(&t.objective)
            && self.goal_problem(&self.objectives[&t.objective]).is_some()
        {
            return None;
        }
        self.candidates
            .values()
            .filter(|c| {
                c.task == task
                    && c.round == t.round
                    && c.gate(self.epoch, &self.spec) == Gate::Approved
            })
            .max_by_key(|c| {
                (
                    !c.staged.is_empty(),
                    c.confirmed_correction.is_some(),
                    c.reviews
                        .values()
                        .filter(|v| v.approve)
                        .map(|v| v.weight)
                        .sum::<u32>(),
                    std::cmp::Reverse(&c.id),
                )
            })
    }
    fn agent_owned(&self, agent: &str, node: &str) -> Result<&Agent> {
        ensure!(
            !self.retired_agents.contains_key(agent),
            "agent permanently retired"
        );
        let current = self
            .agents
            .get(agent)
            .filter(|a| a.node == node)
            .context("unregistered or foreign agent")?;
        self.spec.check_agent_license(current)?;
        Ok(current)
    }
    /// Plans reference only tasks within one objective revision. Compute the
    /// transitive set once, including tasks with multiple changed parents.
    pub fn dependents(&self, root: &str) -> BTreeSet<Id> {
        let mut found = BTreeSet::new();
        let Some(parent) = self.tasks.get(root) else {
            return found;
        };
        let mut children = std::collections::BTreeMap::<&str, Vec<&str>>::new();
        for task in self
            .tasks
            .values()
            .filter(|t| t.objective == parent.objective && t.revision == parent.revision)
        {
            for id in &task.work.depends {
                children.entry(id).or_default().push(&task.id);
            }
        }
        let mut stack = vec![root];
        while let Some(ancestor) = stack.pop() {
            if let Some(ids) = children.remove(ancestor) {
                for id in ids {
                    if found.insert(id.to_owned()) {
                        stack.push(id)
                    }
                }
            }
        }
        found
    }
    fn live_task(&self, id: &str) -> Result<&Task> {
        let t = self.tasks.get(id).context("unknown task")?;
        ensure!(
            !t.cancelled
                && t.accepted.is_none()
                && self.objectives[&t.objective].revision == t.revision,
            "task is closed"
        );
        if let Some(reason) = self.goal_problem(&self.objectives[&t.objective]) {
            anyhow::bail!(reason);
        }
        Ok(t)
    }
    fn own_attempt(&self, id: &str, event: &Event) -> Result<&Attempt> {
        let a = self.attempts.get(id).context("unknown attempt")?;
        self.agent_owned(&a.agent, &event.author)?;
        ensure!(
            a.epoch == self.epoch
                && a.round == self.live_task(&a.task)?.round
                && a.result.is_none()
                && a.failure.is_none()
                && !(a.suspended && self.persistent(&self.tasks[&a.task])),
            "obsolete attempt"
        );
        Ok(a)
    }
    pub(crate) fn define_plan(
        &mut self,
        objective: &str,
        revision: u32,
        tasks: &[Work],
        at: u64,
    ) -> Result<()> {
        let o = self
            .objectives
            .get_mut(objective)
            .context("unknown objective")?;
        ensure!(
            o.revision == revision && !o.planned && !self.dismissed.contains(objective),
            "plan superseded"
        );
        check_plan(tasks)?;
        let target = self.goals.get(objective).and_then(|g| g.target.as_ref());
        if let Some(target) = target {
            target.check_recipe(&self.spec)?;
            ensure!(
                Work::room_for_target(tasks),
                "reserve one criterion for the objective target"
            );
        }
        for w in tasks {
            let mut work = w.clone();
            if let Some(target) = target {
                // Bind the target to the work basis and candidate ID on every peer.
                work.criteria.push(format!(
                    "On the final combined change only, {}.",
                    target.description()
                ));
            }
            work.risk = std::iter::once(&o.title)
                .chain(std::iter::once(&w.title))
                .chain(&w.criteria)
                .fold(w.risk, |current, s| current.max(crate::minimum_risk(s)));
            work.depends = w
                .depends
                .iter()
                .map(|d| task_id(objective, revision, d))
                .collect();
            let key = task_id(objective, revision, &work.key);
            self.tasks.insert(
                key.clone(),
                Task {
                    id: key,
                    objective: objective.to_owned(),
                    revision,
                    work,
                    priority: o.priority,
                    created: at,
                    round: 0,
                    accepted: None,
                    question: None,
                    cancelled: false,
                },
            );
        }
        o.planned = true;
        Ok(())
    }
    pub(crate) fn current(&self, candidate: &str) -> Result<&Candidate> {
        let c = self
            .candidates
            .get(candidate)
            .context("unknown candidate")?;
        let t = self.live_task(&c.task)?;
        ensure!(
            c.round == t.round && c.epoch == self.epoch && c.spec == digest(&self.spec),
            "obsolete candidate"
        );
        Ok(c)
    }
    pub fn review_weight(&self, agent: &str, domain: &str) -> u32 {
        let mut total = 0u32;
        let mut correct = 0u32;
        for c in self
            .candidates
            .values()
            .filter(|c| self.tasks[&c.task].work.domain == domain)
        {
            if let Some(accurate) = self.review_accuracy(c, agent) {
                total += 1;
                if accurate {
                    correct += 1
                }
            }
        }
        (800 + 400 * (correct + 2) / (total + 4)).clamp(800, 1200)
    }
    /// Responses carry the original signed request ID. A peer reconnecting
    /// after an answer does not launch another generation for the same request.
    pub fn unanswered(&self) -> Vec<&Message> {
        let mut answered = BTreeSet::new();
        let mut pending = vec![];
        for m in self.messages.iter().rev() {
            let Channel::Assistance(k) = &m.channel else {
                continue;
            };
            if let Some(id) = m.reply_to.as_ref() {
                answered.insert(id);
                continue;
            }
            if answered.contains(&m.id) {
                continue;
            }
            if let Ok(task) = self.live_task(k)
                && task.question.is_none()
                && m.round == Some(task.round)
            {
                pending.push(m);
            }
        }
        pending
    }
    fn message(
        &mut self,
        id: &str,
        e: &Event,
        channel: Channel,
        agent: Option<Id>,
        text: &str,
    ) -> &mut Message {
        let round = if let Channel::Assistance(k) = &channel {
            self.tasks.get(k).map(|t| t.round)
        } else {
            None
        };
        self.messages.push(Message {
            id: id.into(),
            time: e.time,
            author: e.author.clone(),
            channel,
            agent,
            text: text.into(),
            round,
            target: None,
            reply_to: None,
            handoff: None,
            announcement: false,
        });
        self.messages.last_mut().unwrap()
    }
    /// Validates the signer and references before each mutation. Concurrent obsolete
    /// records are retained in the signed log, but cannot change accepted results.
    pub fn apply(&mut self, id: &str, e: &Event, p: &Policy) -> Result<()> {
        // Local appends and direct extensions sign the entire current frontier.
        let draft = self.expired_draft(e, self.attempts.values());
        self.apply_with_draft(id, e, p, draft)
    }

    pub(crate) fn apply_with_draft(
        &mut self,
        id: &str,
        e: &Event,
        p: &Policy,
        draft: Option<Attempt>,
    ) -> Result<()> {
        let grant = p.grant(&e.author, e.time)?;
        ensure!(
            p.project == e.project && p.epoch == e.epoch && self.epoch == p.epoch,
            "wrong policy"
        );
        let publisher = e.author == p.publisher;
        use Action::*;
        // Contributors can collaborate and propose work. Agent identities,
        // task execution and authoritative validation need a compute grant.
        // Check each signed action, including work by a downgraded peer.
        if !grant.can_execute() {
            ensure!(
                matches!(
                    &e.action,
                    Objective { .. }
                        | RetireAgent { .. }
                        | ChallengeFinding { .. }
                        | ModelTrial {
                            change: crate::TrialAction::Withdraw { .. }
                        }
                        | Plan { .. }
                        | Knowledge { .. }
                        | Mention { .. }
                        | Message { agent: None, .. }
                        | Advice { agent: None, .. }
                ),
                "action requires an execution or project management role"
            );
        }
        match &e.action {
            ModelTrial { change } => self.apply_trial(id, e, p, change)?,
            Project { spec, previous } => {
                ensure!(
                    e.author == p.owner || publisher,
                    "project settings require owner or publisher"
                );
                ensure!(
                    *previous == (self.spec.version != 0).then(|| digest(&self.spec)),
                    "project changed. Reopen the specification to review the latest version"
                );
                ensure!(
                    self.spec.allowed_model_licenses.is_none()
                        || spec.allowed_model_licenses.is_some(),
                    "Keep the explicit model license list when revising this project"
                );
                spec.check()?;
                self.spec = spec.as_ref().clone();
                self.snapshot = None;
                self.publication_order.clear();
                self.publication_failure = None;
                self.intake = None;
                if let Some(grant) = &mut self.renewals {
                    grant.revision = id.into();
                    grant.terms = None;
                }
            }
            Snapshot { snapshot } => {
                ensure!(
                    (publisher || p.owner == e.author)
                        && snapshot.spec == digest(&self.spec)
                        && valid_hash(&snapshot.manifest)
                        && snapshot.chunks.len() <= 8192
                        && snapshot.chunks.iter().all(|k| valid_hash(k)),
                    "unauthorized or invalid snapshot"
                );
                self.snapshot = Some(snapshot.clone());
            }
            Profile { agent } => {
                ensure!(agent.node == e.author, "foreign profile");
                agent.check()?;
                let key = agent.id();
                ensure!(
                    !self.retired_agents.contains_key(&key),
                    "agent permanently retired"
                );
                // A license change must never prevent an owner from withdrawing
                // every capability, even for a profile from an older release.
                let withdrawing = agent.capabilities.is_empty()
                    && self.agents.get(&key).is_some_and(|old| {
                        let mut empty = old.clone();
                        empty.capabilities.clear();
                        empty == *agent
                    });
                if !withdrawing {
                    self.spec.check_agent_license(agent)?;
                }
                if let Some(old) = self.agents.get(&key) {
                    ensure!(old.family == agent.family, "model family is immutable");
                    ensure!(
                        old.weight_license.is_none() || old.weight_license == agent.weight_license,
                        "Cannot replace the license of an existing model identity"
                    );
                }
                self.agents.insert(key, agent.clone());
            }
            RetireAgent { agent } => {
                let prior = self.agents.get_mut(agent).context("unknown agent")?;
                ensure!(
                    prior.node == e.author,
                    "only the owning device can retire an agent"
                );
                ensure!(
                    !self.retired_agents.contains_key(agent),
                    "agent already retired"
                );
                prior.capabilities.clear();
                self.retired_agents.insert(agent.clone(), id.to_owned());
            }
            Objective {
                id,
                title,
                revision,
                priority,
            }
            | Goal {
                id,
                title,
                revision,
                priority,
                ..
            } => {
                let goal = if let Goal { goal, .. } = &e.action {
                    ensure!(grant.maintain(), "goal changes require a maintainer");
                    goal.check(&self.spec)?;
                    Some(goal)
                } else {
                    None
                };
                ensure!(
                    valid_name(id) && !title.trim().is_empty() && title.len() <= 16384,
                    "invalid objective"
                );
                let old = self.objectives.get(id);
                ensure!(
                    old.is_none_or(|o| o.revision.checked_add(1) == Some(*revision))
                        && (old.is_some() || *revision == 1),
                    "revision conflict"
                );
                ensure!(
                    grant.maintain() || (old.is_none() && *priority <= Priority::Improvement),
                    "not authorized to redirect"
                );
                ensure!(
                    !self
                        .objectives
                        .values()
                        .any(|o| o.id != *id && o.title.trim().eq_ignore_ascii_case(title.trim())),
                    "objective already exists"
                );
                self.dismissed.remove(id);
                if let Some(goal) = goal {
                    self.goals.insert(id.clone(), goal.clone());
                } else {
                    self.goals.remove(id);
                }
                self.objectives.insert(
                    id.clone(),
                    crate::Objective {
                        id: id.clone(),
                        title: title.clone(),
                        priority: *priority,
                        revision: *revision,
                        created: e.time,
                        planned: false,
                    },
                );
            }
            Intake {
                previous,
                spec,
                settings,
            } => {
                ensure!(
                    publisher && grant.trusted && grant.maintain(),
                    "only the publisher can manage intake"
                );
                ensure!(
                    *spec == digest(&self.spec) && previous.as_deref() == self.intake_revision(),
                    "intake or project changed. Inspect it again"
                );
                if let Some(settings) = settings {
                    settings.check(&self.spec)?;
                }
                self.intake = Some(crate::Intake {
                    grant: id.into(),
                    epoch: e.epoch,
                    spec: spec.clone(),
                    settings: settings.clone(),
                });
            }
            DismissIntake {
                objective,
                revision,
            } => {
                ensure!(
                    publisher && grant.trusted && grant.maintain(),
                    "only the publisher can dismiss incoming work"
                );
                ensure!(
                    self.objectives
                        .get(objective)
                        .is_some_and(|o| o.revision == *revision)
                        && self.dismissible(objective),
                    "request changed or already at integration. Review the current work"
                );
                self.dismissed.insert(objective.clone());
                for task in self
                    .tasks
                    .values_mut()
                    .filter(|t| t.objective == *objective && t.revision == *revision)
                {
                    task.cancelled = true;
                }
            }
            ImportIssue {
                grant: revision, ..
            }
            | FollowUp {
                grant: revision, ..
            } => {
                ensure!(
                    publisher && grant.trusted && grant.maintain(),
                    "only the publisher can import work"
                );
                self.admit(e, revision)?;
            }
            MaintenanceWindow { scope, terms } => {
                self.apply_renewal_window(id, e, p, scope, *terms)?;
            }
            Opportunity {
                basis,
                agent,
                title,
                reference,
                evidence,
            } => {
                ensure!(
                    self.agent_owned(agent, &e.author)?
                        .capabilities
                        .contains("discover"),
                    "agent cannot propose maintenance"
                );
                ensure!(
                    substantive(title)
                        && title.len() <= 256
                        && reference.len() <= 1024
                        && !reference.trim().is_empty()
                        && substantive(evidence)
                        && (32..=4096).contains(&evidence.trim().len())
                        && minimum_risk(title) == Risk::Routine
                        && minimum_risk(evidence) == Risk::Routine,
                    "unsafe or incomplete maintenance proposal"
                );
                let terms = title_terms(title);
                ensure!(
                    !terms.is_empty()
                        && !self
                            .objectives
                            .values()
                            .any(|o| similar_title(&terms, &o.title))
                        && !self
                            .tasks
                            .values()
                            .any(|t| similar_title(&terms, &t.work.title)),
                    "similar work already exists"
                );
                let renewal = self.maintenance_origin(basis, reference, evidence, e.time)?;
                let mut links = vec![basis.clone(), agent.clone()];
                if let Some(origin) = &renewal {
                    self.renewals
                        .as_mut()
                        .context("missing renewal window")?
                        .used += 1;
                    links.extend([origin.grant.clone(), origin.predecessor.clone()]);
                }
                let note = Note {
                    title: title.clone(),
                    text: format!("{evidence}\n\nReference · {reference}"),
                    evidence: vec![],
                    alternatives: vec![],
                    links,
                };
                self.note_order.push(id.into());
                self.knowledge.insert(id.into(), note);
                self.maintenance.insert(
                    basis.clone(),
                    MaintenanceSource {
                        agent: agent.clone(),
                        note: id.into(),
                        renewal,
                        last_delivery: None,
                    },
                );
                self.objectives.insert(
                    basis.clone(),
                    crate::Objective {
                        id: basis.clone(),
                        title: title.clone(),
                        priority: Priority::Improvement,
                        revision: 1,
                        created: e.time,
                        planned: false,
                    },
                );
            }
            Plan {
                objective,
                revision,
                tasks,
            } => {
                self.define_plan(objective, *revision, tasks, e.time)?;
            }
            Claim {
                task,
                agent,
                attempt,
                score,
                until,
                basis,
            } => {
                ensure!(
                    !self.paused
                        && valid_name(attempt)
                        && *until > e.time
                        && until.saturating_sub(e.time) <= 1800
                        && *score <= 1_000_000,
                    "invalid lease"
                );
                let worker = self.agent_owned(agent, &e.author)?;
                ensure!(
                    self.spec.allowed_providers.contains(&worker.provider),
                    "provider is not authorized for this project"
                );
                let t = self.live_task(task)?;
                ensure!(
                    t.work.can_implement(&worker.capabilities),
                    "worker lacks the task capability"
                );
                ensure!(
                    t.question.is_none()
                        && t.work
                            .depends
                            .iter()
                            .all(|k| self.tasks[k].accepted.is_some()),
                    "task blocked"
                );
                let current = t.basis(&self.spec);
                // Old records omit the basis. New writers bind it in the same
                // transaction as the event's parent frontier.
                let input = basis.as_ref().unwrap_or(&current);
                ensure!(
                    input.work == current.work
                        && (input.spec == current.spec
                            || self.publication_path(&input.spec).is_ok()),
                    "claim uses a different plan or unrelated project inputs"
                );
                if let Some(a) = self.attempts.get(attempt) {
                    ensure!(
                        a.basis.is_empty() || a.basis == input.spec,
                        "cannot renew a claim across revisions"
                    );
                    ensure!(
                        a.task == *task && a.agent == *agent && a.score == *score && !a.suspended,
                        "lease identity changed"
                    );
                    self.own_attempt(attempt, e)?;
                    self.attempts.get_mut(attempt).unwrap().until = *until;
                } else {
                    self.attempts.insert(
                        attempt.clone(),
                        Attempt {
                            basis: input.spec.clone(),
                            id: attempt.clone(),
                            task: task.clone(),
                            agent: agent.clone(),
                            score: *score,
                            until: *until,
                            round: t.round,
                            started: false,
                            epoch: p.epoch,
                            updated: e.time,
                            contributors: BTreeSet::new(),
                            restored_draft: None,
                            checkpoint: None,
                            artifact: None,
                            suspended: false,
                            failure: None,
                            result: None,
                            usage: Usage::default(),
                        },
                    );
                    if let Some(source) = draft {
                        self.claim_drafts.insert(attempt.clone(), source);
                    }
                }
            }
            Start { attempt } => {
                let a = self.own_attempt(attempt, e)?;
                ensure!(
                    !self.paused && !a.suspended && a.until > e.time && !a.started,
                    "inactive claim"
                );
                self.attempts.get_mut(attempt).unwrap().started = true;
            }
            Checkpoint {
                attempt,
                summary,
                artifact,
                suspend,
                continued_from,
            } => {
                let active = self.own_attempt(attempt, e)?;
                ensure!(active.started || *suspend, "no running attempt");
                let (previous, converted) = if let Some(key) = continued_from {
                    // Use the immutable source as seen at claim time, even
                    // if its author subsequently worked on a partition.
                    let pinned = self.claim_drafts.get(attempt).filter(|source| {
                        source.id == *key
                            && &source.artifact == artifact
                            && e.time >= source.until
                            && e.time < active.until
                            && active.basis == digest(&self.spec)
                            && !self.paused
                    });
                    let old = pinned
                        .or_else(|| self.attempts.get(key))
                        .context("missing earlier attempt")?;
                    let correction = if old.round == active.round {
                        self.correction(old)
                    } else {
                        let prior = self
                            .ci_draft(&self.tasks[&active.task], p, e.time)
                            .context("no current failed publication for this handoff")?;
                        ensure!(
                            prior.attempt == old.id
                                && active.started
                                && active.until > e.time
                                && !*suspend
                                && artifact.as_ref() != Some(&prior.artifact),
                            "not a fresh draft of the failed publication"
                        );
                        Some(prior)
                    };
                    let moved = old.basis != active.basis
                        && active.basis == digest(&self.spec)
                        && self
                            .previous_inputs(&self.tasks[&active.task], old)
                            .is_some();
                    let saved_draft = (pinned.is_some() || old.suspended || old.failure.is_some())
                        && old.artifact.is_some()
                        && (&old.artifact == artifact || (moved && artifact.is_some()));
                    // A correction is a new draft of the source edits. Its bytes
                    // differ from the rejected candidate and exclude generated
                    // outputs. This grants authorship only, never approval.
                    ensure!(
                        key != attempt
                            && old.task == active.task
                            && old.epoch == active.epoch
                            && (old.basis == active.basis || moved)
                            && (saved_draft || (correction.is_some() && artifact.is_some()))
                            && !active.suspended
                            && active.artifact.is_none(),
                        "unrelated or inactive handoff"
                    );
                    let mut names = old.contributors.clone();
                    if let Some(candidate) = correction {
                        names.extend(candidate.authors.iter().cloned());
                    }
                    names.insert(old.agent.clone());
                    (names, moved || correction.is_some())
                } else {
                    (BTreeSet::new(), false)
                };
                ensure!(
                    summary.len() <= 8192 && artifact.as_deref().is_none_or(valid_hash),
                    "bad checkpoint"
                );
                let a = self.attempts.get_mut(attempt).unwrap();
                a.updated = e.time;
                a.contributors.extend(previous);
                if converted {
                    a.restored_draft.clone_from(artifact);
                }
                a.checkpoint = Some(summary.clone());
                if let Some(id) = artifact {
                    a.artifact = Some(id.clone());
                }
                a.suspended |= *suspend;
            }
            Continue {
                attempt,
                summary,
                artifact,
                usage,
            } => {
                let a = self.own_attempt(attempt, e)?;
                let t = &self.tasks[&a.task];
                ensure!(
                    a.started
                        && !a.suspended
                        && a.until > e.time
                        && (a.basis == digest(&self.spec) || self.previous_inputs(t, a).is_some())
                        && a.artifact.as_ref() == Some(artifact)
                        && summary.len() <= 1024
                        && substantive(summary)
                        && self.can_continue(t, attempt, artifact),
                    "a continuation needs a new saved draft, a next step and room in this round"
                );
                let a = self.attempts.get_mut(attempt).unwrap();
                a.updated = e.time;
                a.checkpoint = Some(summary.clone());
                a.usage = usage.clone();
                a.suspended = true;
                self.continuations.push(attempt.clone());
            }
            Failed {
                attempt,
                reason,
                usage,
            } => {
                self.own_attempt(attempt, e)?;
                ensure!(
                    !reason.trim().is_empty() && reason.len() <= 8192,
                    "failure needs a reason"
                );
                let a = self.attempts.get_mut(attempt).unwrap();
                a.failure = Some(reason.clone());
                a.usage = usage.clone();
            }
            Submit {
                attempt,
                artifact,
                changes,
                coauthors,
                usage,
                rebased_from,
            } => {
                let a = self.own_attempt(attempt, e)?;
                ensure!(
                    a.started && !a.suspended && valid_hash(artifact),
                    "invalid submission"
                );
                let t = &self.tasks[&a.task];
                let mut authors = coauthors.clone();
                authors.extend(a.contributors.iter().cloned());
                authors.insert(a.agent.clone());
                // A concurrent integration may sort before an offline submission.
                // Reconstruct the claim's exact inputs, preserving its original ID.
                let previous;
                let spec = if a.basis.is_empty() || a.basis == digest(&self.spec) {
                    &self.spec
                } else {
                    previous = self.publication_path(&a.basis)?.0;
                    &previous
                };
                if let Some(source) = rebased_from {
                    let (c, _) = self.rebase_source(source, t, &a.agent, &digest(spec))?;
                    ensure!(c.changes == *changes, "rebased repositories changed");
                    authors.extend(c.authors.iter().cloned());
                }
                // A worker who supplied guidance used by a task must remain
                // independent from that task's eventual review panel.
                authors.extend(
                    self.messages
                        .iter()
                        .filter(|m| {
                            m.reply_to.is_some()
                                && m.round == Some(a.round)
                                && matches!(&m.channel,Channel::Assistance(k) if k==&a.task)
                        })
                        .filter_map(|m| m.agent.clone()),
                );
                ensure!(
                    authors.iter().all(|k| self
                        .agents
                        .get(k)
                        .is_some_and(|agent| self.spec.check_agent_license(agent).is_ok())),
                    "unknown coauthor or model license outside project policy"
                );
                ensure!(
                    changes
                        .iter()
                        .all(|k| spec.repos.iter().any(|r| r.name == *k))
                        && (spec.repos.is_empty() || !changes.is_empty()),
                    "invalid target repositories"
                );
                let key = candidate_id(attempt, artifact, t, spec, &e.policy);
                let weights = self
                    .agents
                    .keys()
                    .map(|k| (k.clone(), self.review_weight(k, &t.work.domain)))
                    .collect();
                let c = Candidate {
                    rebased_from: rebased_from.clone(),
                    measurement: self
                        .final_target(t)
                        .filter(|_| a.basis == digest(&self.spec))
                        .cloned(),
                    id: key.clone(),
                    attempt: attempt.clone(),
                    task: t.id.clone(),
                    round: t.round,
                    spec: digest(spec),
                    epoch: p.epoch,
                    artifact: artifact.clone(),
                    changes: changes.clone(),
                    authors,
                    risk: t.work.risk,
                    created: e.time,
                    checks: vec![],
                    validator: None,
                    weights,
                    reviews: Map::new(),
                    visual: None,
                    permit: false,
                    staged: Map::new(),
                    receipts: vec![],
                    adopted: vec![],
                    published: false,
                    reopened: false,
                    invalidated_by: None,
                    repeated_ci: None,
                    confirmed_correction: None,
                };
                let a = self.attempts.get_mut(attempt).unwrap();
                a.result = Some(key.clone());
                a.usage = usage.clone();
                self.candidates.insert(key, c);
            }
            Reproduce {
                candidate,
                observations,
            } => {
                self.reproduce(id, e, p, candidate, observations)?;
            }
            ChallengeFinding { record, reason } => self.challenge(id, e, record, reason)?,
            ResolveFinding {
                record,
                challenge,
                uphold,
                reason,
            } => {
                ensure!(
                    grant.maintain(),
                    "only a maintainer can resolve a challenge"
                );
                self.resolve(id, e, record, challenge, *uphold, reason)?;
            }
            Validate { candidate, checks } => {
                let c = self.current(candidate)?;
                ensure!(
                    grant.trusted && c.validator.is_none() && !checks.is_empty(),
                    "validation unavailable"
                );
                ensure!(
                    c.allows_validation_on(&self.agents, &e.author)
                        && c.independent(p, &self.agents, &e.author),
                    "high-risk changes require a different validation node and public projects require an independent operator"
                );
                let unique: BTreeSet<_> = checks.iter().map(|f| &f.check).collect();
                ensure!(
                    unique.len() == checks.len()
                        && checks.iter().all(|f| valid_name(&f.check)
                            && valid_hash(&f.proof)
                            && f.valid_failure(&self.spec))
                        && self.spec.checks.iter().all(|r| unique.contains(&r.name)),
                    "missing required evidence"
                );
                let c = self.candidates.get_mut(candidate).unwrap();
                c.validator = Some(e.author.clone());
                c.checks = checks.clone();
            }
            Review {
                candidate,
                reviewer,
                approve,
                blocking,
                evidence,
                reruns,
                suggestion,
            } => {
                let c = self.current(candidate)?;
                ensure!(
                    grant.trusted && c.gate(self.epoch, &self.spec) == Gate::Review,
                    "review closed or untrusted"
                );
                ensure!(
                    !c.authors.contains(reviewer) && !c.reviews.contains_key(reviewer),
                    "self or duplicate review"
                );
                ensure!(
                    c.independent(p, &self.agents, &e.author),
                    "public reviews require a new, independent operator"
                );
                ensure!(
                    review_evidence(&self.tasks[&c.task].work, evidence)
                        && !(*blocking && *approve),
                    "insufficient independent review evidence"
                );
                if let Some(idea) = suggestion {
                    ensure!(
                        *approve
                            && !*blocking
                            && c.risk == Risk::Routine
                            && self.suggestion_grant(&self.tasks[&c.task])
                                == Some(idea.grant.as_str()),
                        "follow-ups require an authorized, nonblocking routine approval"
                    );
                    idea.check()?;
                }
                let checks: BTreeSet<_> = reruns.iter().map(|f| &f.check).collect();
                let mut proofs: BTreeSet<_> = c
                    .checks
                    .iter()
                    .chain(c.reviews.values().flat_map(|r| &r.reruns))
                    .map(|f| &f.proof)
                    .collect();
                ensure!(
                    checks.len() == reruns.len()
                        && checks.len() == self.spec.checks.len()
                        && self.spec.checks.iter().all(|c| checks.contains(&c.name))
                        && reruns.iter().all(|f| valid_hash(&f.proof)
                            && proofs.insert(&f.proof)
                            && f.valid_failure(&self.spec)
                            && (f.passed || *blocking)),
                    "independent reruns must cover every check and identify all failures"
                );
                let worker = self.agent_owned(reviewer, &e.author)?;
                ensure!(
                    self.spec.allowed_providers.contains(&worker.provider)
                        && worker.capabilities.contains("review"),
                    "unauthorized reviewer"
                );
                let visual = worker.visual_review();
                let family = worker.family.clone();
                ensure!(
                    c.risk == Risk::Routine
                        || c.reviews.len() < 2
                        || c.reviews.values().any(|v| v.family != family),
                    "independent model family required"
                );
                let weight = c.weights.get(reviewer).copied().unwrap_or(1000);
                self.candidates.get_mut(candidate).unwrap().reviews.insert(
                    reviewer.clone(),
                    Vote {
                        reviewer: reviewer.clone(),
                        family,
                        weight,
                        visual,
                        approve: *approve,
                        blocking: *blocking,
                        evidence: evidence.clone(),
                        reruns: reruns.clone(),
                        suggestion: suggestion.clone(),
                    },
                );
            }
            VisualAssessment {
                candidate,
                proofs,
                approve,
                evidence,
            } => {
                let c = self.current(candidate)?;
                ensure!(
                    grant.trusted
                        && grant.maintain()
                        && c.gate(self.epoch, &self.spec) == Gate::Visual,
                    "no authorized visual assessment pending"
                );
                ensure!(
                    !proofs.is_empty() && *proofs == c.visual_proofs(&self.spec),
                    "all current visual evidence is required"
                );
                ensure!(
                    review_evidence(&self.tasks[&c.task].work, evidence),
                    "describe the visual result"
                );
                self.candidates.get_mut(candidate).unwrap().visual = Some(VisualReview {
                    author: e.author.clone(),
                    proofs: proofs.clone(),
                    approve: *approve,
                    evidence: evidence.clone(),
                });
            }
            Permit { candidate } => {
                ensure!(
                    e.author == p.owner
                        && self.current(candidate)?.gate(self.epoch, &self.spec)
                            == Gate::Permission,
                    "owner permission not applicable"
                );
                self.candidates.get_mut(candidate).unwrap().permit = true;
            }
            Publication { candidate, stage } => {
                let c = self.current(candidate)?;
                ensure!(
                    !self.paused && self.publishing().is_none_or(|v| v.id == *candidate),
                    "another publication is outstanding or the project was paused"
                );
                ensure!(
                    publisher
                        && self.spec.publish
                        && p.allow_publish
                        && self.winner(&c.task).is_some_and(|w| w.id == *candidate),
                    "publisher unavailable or policy changed"
                );
                ensure!(
                    stage.pr > 0
                        && c.changes.contains(&stage.repo)
                        && self.spec.revisions().get(&stage.repo) == Some(&stage.base)
                        && std::iter::once(&stage.head)
                            .chain(stage.merge.iter())
                            .all(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())),
                    "invalid publication stage"
                );
                if let Some(old) = c.staged.get(&stage.repo) {
                    ensure!(
                        old.pr == stage.pr
                            && old.head == stage.head
                            && (old.merge.is_none() || old.merge == stage.merge),
                        "conflicting remote receipt"
                    );
                }
                self.candidates
                    .get_mut(candidate)
                    .unwrap()
                    .staged
                    .insert(stage.repo.clone(), stage.clone());
            }
            RejectRepeatedCorrection {
                failure,
                candidate,
                compared,
            } => {
                let (event, proof) = self
                    .publication_failure
                    .as_ref()
                    .context("no pending CI failure")?;
                let old = self.failed_stage(p, e.time, proof)?;
                let retry = self.current(candidate)?;
                let task = &self.tasks[&retry.task];
                ensure!(
                    publisher
                        && failure == event
                        && self.ci_source(task).is_some()
                        && task.question.is_none()
                        && retry.changes == old.changes
                        && retry.staged.is_empty()
                        && compared[0] == old.artifact
                        && compared[1] == retry.artifact
                        && matches!(
                            retry.gate(self.epoch, &self.spec),
                            Gate::Tests
                                | Gate::Review
                                | Gate::Visual
                                | Gate::Permission
                                | Gate::Approved
                        ),
                    "not an active correction for this publisher's failed stage"
                );
                self.candidates.get_mut(candidate).unwrap().repeated_ci = Some(id.into());
            }
            ConfirmClosed {
                candidate,
                failure,
                correction,
                closed,
            } => {
                ensure!(
                    publisher,
                    "only the current publisher can confirm closed pull requests"
                );
                let (event, proof) = self
                    .publication_failure
                    .as_ref()
                    .context("no pending CI failure")?;
                ensure!(
                    event == failure
                        && proof.candidate == *candidate
                        && self.approved_correction(p, e.time)?.id == *correction
                        && self.candidates[candidate].staged == *closed,
                    "wrong failure, correction or publication journal"
                );
                self.closed_publications
                    .insert(candidate.clone(), id.into());
                self.candidates
                    .get_mut(correction)
                    .unwrap()
                    .confirmed_correction = Some(id.into());
                self.publication_failure = None;
            }
            Accept {
                candidate,
                receipts,
            } => {
                ensure!(publisher && !self.paused, "publisher unavailable");
                let c = self.current(candidate)?;
                let task = c.task.clone();
                ensure!(
                    self.winner(&task).is_some_and(|w| w.id == *candidate),
                    "candidate has not won approval"
                );
                let t = &self.tasks[&task];
                ensure!(
                    t.question.is_none()
                        && t.work
                            .depends
                            .iter()
                            .all(|k| self.tasks[k].accepted.is_some()),
                    "unresolved dependencies"
                );
                ensure!(
                    self.spec.repos.is_empty() || (p.allow_publish && self.spec.publish),
                    "project is observation only"
                );
                let bases = self.spec.revisions();
                ensure!(
                    receipts.len() == c.changes.len()
                        && c.changes
                            .iter()
                            .all(|r| receipts.iter().any(|s| &s.repo == r
                                && bases.get(r) == Some(&s.base)
                                && s.pr > 0
                                && [&s.head, &s.merge]
                                    .iter()
                                    .all(|h| h.len() == 40
                                        && h.bytes().all(|b| b.is_ascii_hexdigit())))),
                    "missing publication receipt"
                );
                ensure!(
                    receipts
                        .iter()
                        .all(|r| c
                            .staged
                            .get(&r.repo)
                            .is_some_and(|s| s.merge.as_ref() == Some(&r.merge)
                                && s.pr == r.pr
                                && s.head == r.head)),
                    "publication journal is incomplete"
                );
                let c = self.candidates.get_mut(candidate).unwrap();
                c.published = true;
                c.receipts = receipts.clone();
                self.tasks.get_mut(&task).unwrap().accepted = Some(candidate.clone());
                self.maintenance_delivered(&task, e.time);
                for receipt in receipts {
                    if let Some(repo) = self.spec.repos.iter_mut().find(|r| r.name == receipt.repo)
                    {
                        repo.revision = receipt.merge.clone();
                    }
                }
                if !receipts.is_empty() {
                    self.publication_order.push(candidate.clone());
                }
            }
            Adopt { candidate, commits } => {
                ensure!(
                    publisher
                        && grant.trusted
                        && !self.paused
                        && !self.spec.publish
                        && !self.spec.checks.is_empty(),
                    "only the trusted publisher may reconcile a proposal"
                );
                let c = self.current(candidate)?;
                let task = c.task.clone();
                let t = &self.tasks[&task];
                ensure!(
                    !c.changes.is_empty()
                        && c.staged.is_empty()
                        && self.winner(&task).is_some_and(|w| w.id == *candidate)
                        && t.question.is_none()
                        && t.work
                            .depends
                            .iter()
                            .all(|k| self.tasks[k].accepted.is_some()),
                    "candidate is not ready"
                );
                let bases = self.spec.revisions();
                ensure!(
                    commits.len() == c.changes.len()
                        && c.changes
                            .iter()
                            .all(|repo| commits.iter().any(|entry| &entry.repo == repo
                                && bases.get(repo) == Some(&entry.base)
                                && entry.commit != entry.base
                                && [&entry.commit, &entry.tree].iter().all(|id| id.len() == 40
                                    && id.bytes().all(|b| b.is_ascii_hexdigit())))),
                    "missing or stale external commit"
                );
                self.candidates.get_mut(candidate).unwrap().adopted = commits.clone();
                self.tasks.get_mut(&task).unwrap().accepted = Some(candidate.clone());
                self.maintenance_delivered(&task, e.time);
                for receipt in commits {
                    if let Some(repo) = self.spec.repos.iter_mut().find(|r| r.name == receipt.repo)
                    {
                        repo.revision = receipt.commit.clone();
                    }
                }
                self.publication_order.push(candidate.clone());
            }
            Reopen {
                task,
                round,
                reason,
                ..
            }
            | ReopenAfterCheck {
                task,
                round,
                reason,
                ..
            } => {
                let accepted = match &e.action {
                    Reopen { accepted, .. } => accepted.as_ref(),
                    ReopenAfterCheck { failure, .. } => {
                        let old = self.failed_stage(p, e.time, failure)?;
                        ensure!(
                            publisher
                                && old.task == *task
                                && old.round == *round
                                && self.winner(task).is_some_and(|w| w.id == old.id)
                                && self.state(&self.tasks[task], e.time) == State::Integration,
                            "only the current publisher can attest to failed CI on the winning stage"
                        );
                        None
                    }
                    _ => unreachable!(),
                };
                ensure!(
                    grant.maintain() && !reason.trim().is_empty(),
                    "authorized defect report required"
                );
                let t = self.tasks.get(task).context("unknown task")?;
                ensure!(
                    !t.cancelled && self.objectives[&t.objective].revision == t.revision,
                    "task is closed"
                );
                ensure!(
                    t.round == *round && t.accepted.as_ref() == accepted && t.question.is_none(),
                    "task has changed. Review its current state"
                );
                ensure!(reason.len() <= 8192, "reason is too long");
                let mut affected = if accepted.is_some() {
                    self.dependents(task)
                } else {
                    BTreeSet::new()
                };
                affected.insert(task.clone());
                affected.retain(|id| !self.tasks[id].cancelled);
                ensure!(
                    affected.iter().all(|id| self.tasks[id].round < u32::MAX),
                    "too many revisions"
                );
                ensure!(
                    !self.candidates.values().any(|c| affected.contains(&c.task)
                        && c.round == self.tasks[&c.task].round
                        && !c.integrated()
                        && c.staged.values().any(|s| s.merge.is_some())),
                    "reconcile the in-progress repository publication before reopening this work"
                );
                for candidate in self
                    .candidates
                    .values_mut()
                    .filter(|c| affected.contains(&c.task) && self.tasks[&c.task].round == c.round)
                {
                    if accepted == Some(&candidate.id) {
                        candidate.reopened = true;
                    } else if !matches!(
                        candidate.gate(self.epoch, &self.spec),
                        Gate::Failed | Gate::Rejected
                    ) {
                        candidate.invalidated_by = Some(task.clone());
                    }
                }
                for key in affected {
                    let changed = self.tasks.get_mut(&key).unwrap();
                    changed.accepted = None;
                    changed.question = None;
                    changed.round += 1;
                }
                if let ReopenAfterCheck { failure, .. } = &e.action {
                    self.publication_failure = Some((id.into(), failure.clone()));
                }
                self.message(id, e, Channel::Task(task.clone()), None, reason);
            }
            Handoff {
                attempt,
                summary,
                artifact,
                usage,
            } => {
                let a = self.own_attempt(attempt, e)?;
                ensure!(
                    a.started
                        && !a.suspended
                        && substantive(summary)
                        && summary.len() <= 4096
                        && artifact.as_deref().is_none_or(valid_hash),
                    "inactive or incomplete handoff"
                );
                let task = a.task.clone();
                let agent = a.agent.clone();
                ensure!(
                    self.messages
                        .iter()
                        .filter(|m| m.handoff.is_some()
                            && m.round == Some(a.round)
                            && matches!(&m.channel,Channel::Assistance(k) if k==&task))
                        .count()
                        < 2,
                    "too many assistance requests for this round"
                );
                let a = self.attempts.get_mut(attempt).unwrap();
                a.updated = e.time;
                a.checkpoint = Some(summary.clone());
                if artifact.is_some() {
                    a.artifact = artifact.clone();
                }
                a.suspended = true;
                a.usage = usage.clone();
                self.message(id, e, Channel::Assistance(task), Some(agent), summary)
                    .handoff = Some(attempt.clone());
            }
            Mention {
                task,
                round,
                target,
                text,
            } => {
                let t = self.live_task(task)?;
                let responder = self.agents.get(target).context("unknown agent")?;
                self.spec.check_agent_license(responder)?;
                ensure!(
                    *round == t.round
                        && responder.capabilities.contains("assist")
                        && !text.trim().is_empty()
                        && text.len() <= 12000,
                    "agent unavailable or request is stale"
                );
                self.message(id, e, Channel::Assistance(task.clone()), None, text)
                    .target = Some(target.clone());
            }
            Advice {
                request,
                agent,
                text,
            } => {
                let msg = self
                    .messages
                    .iter()
                    .find(|m| m.id == *request)
                    .context("unknown assistance request")?;
                let Channel::Assistance(task) = &msg.channel else {
                    anyhow::bail!("not a request for assistance")
                };
                ensure!(
                    msg.reply_to.is_none()
                        && msg.round == Some(self.live_task(task)?.round)
                        && !text.trim().is_empty()
                        && text.len() <= 12000,
                    "stale or invalid response"
                );
                if let Some(a) = agent {
                    ensure!(
                        self.agent_owned(a, &e.author)?
                            .capabilities
                            .contains("assist")
                            && substantive(text)
                            && msg.agent.as_ref() != Some(a)
                            && msg.target.as_ref().is_none_or(|t| t == a),
                        "wrong responder"
                    );
                    ensure!(
                        !self
                            .messages
                            .iter()
                            .any(|m| m.reply_to.as_ref() == Some(request)
                                && m.agent.as_ref() == Some(a)),
                        "agent already answered"
                    );
                }
                self.message(
                    id,
                    e,
                    Channel::Assistance(task.clone()),
                    agent.clone(),
                    text,
                )
                .reply_to = Some(request.clone());
            }
            Message {
                channel,
                agent,
                text,
            } => {
                ensure!(
                    !text.trim().is_empty() && text.len() <= 65536,
                    "empty or oversized message"
                );
                if let Some(a) = agent {
                    self.agent_owned(a, &e.author)?;
                }
                match channel {
                    Channel::Task(k) => ensure!(self.tasks.contains_key(k), "unknown task"),
                    Channel::Assistance(k) => {
                        self.live_task(k)?;
                        ensure!(
                            agent.is_none() && text.len() <= 12000,
                            "use a handoff for agent requests"
                        );
                    }
                    Channel::Review(k) => {
                        ensure!(self.candidates.contains_key(k), "unknown candidate")
                    }
                    Channel::Direct(k) => {
                        p.grant(k, e.time)?;
                        ensure!(
                            text.starts_with("hpke1."),
                            "direct messages must be encrypted"
                        );
                    }
                    _ => {}
                }
                self.message(id, e, channel.clone(), agent.clone(), text);
            }
            Knowledge { note } => {
                ensure!(
                    !note.title.trim().is_empty()
                        && !note.text.trim().is_empty()
                        && note.text.len() <= 65536,
                    "invalid knowledge"
                );
                self.note_order.push(id.into());
                self.knowledge.insert(id.into(), note.clone());
            }
            Announcement { text } => {
                ensure!(
                    p.owner == e.author,
                    "only the organization owner can announce"
                );
                ensure!(
                    !text.trim().is_empty() && text.len() <= 12000,
                    "empty or oversized announcement"
                );
                self.message(id, e, Channel::Organization, None, text)
                    .announcement = true;
            }
            Pause { paused } => {
                ensure!(grant.maintain(), "insufficient permission");
                self.project_control = Some(id.into());
                self.project_paused = *paused;
                self.paused = self.project_paused || self.organization_paused;
            }
            OrganizationPause { paused } => {
                ensure!(
                    p.owner == e.author,
                    "only the organization owner can pause all projects"
                );
                // Older projections only stored the effective project flag.
                if !self.organization_paused {
                    self.project_paused = self.paused;
                }
                self.organization_paused = *paused;
                self.organization_control = Some(id.into());
                self.paused = self.project_paused || self.organization_paused;
            }
            Question { task, round, text }
            | Answer {
                task, round, text, ..
            } => {
                let live = self.live_task(task)?;
                ensure!(
                    live.round == *round,
                    "task has changed. Review its current round"
                );
                if let Answer { question, .. } = &e.action {
                    ensure!(
                        live.question.as_ref() == Some(question),
                        "the question has changed. Review it before answering"
                    );
                }
                ensure!(
                    !text.trim().is_empty() && text.len() <= 8192,
                    "invalid question or answer"
                );
                let is_answer = matches!(e.action, Answer { .. });
                ensure!(!is_answer || grant.maintain(), "maintainer answer required");
                let t = self.tasks.get_mut(task).unwrap();
                if is_answer {
                    ensure!(t.question.is_some(), "no outstanding question");
                    t.round = t.round.checked_add(1).context("too many revisions")?;
                    t.question = None;
                } else {
                    ensure!(t.question.is_none(), "question pending");
                    t.question = Some(text.clone());
                }
                self.message(id, e, Channel::Task(task.clone()), None, text);
            }
            Cancel { task, round } => {
                ensure!(grant.maintain(), "maintainer required");
                ensure!(
                    self.live_task(task)?.round == *round,
                    "task has changed. Review its current round"
                );
                self.tasks.get_mut(task).unwrap().cancelled = true;
            }
        }
        self.record_recovery(&e.action);
        Ok(())
    }
}
