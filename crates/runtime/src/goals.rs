//! Goals survive model calls, node changes and interruptions. Only named
//! project checks can supply measurements. An agent never supplies a verdict.
use super::*;
use kithrail_isolation::Report;
use std::collections::{BTreeMap, BTreeSet};

/// A cancelled task stays in the signed plan. Its unfinished descendants
/// cannot resume until the owner revises that plan. Do not turn this into
/// an objective-wide scheduling hold for unrelated tasks.
pub(super) fn cancelled_dependencies<'a>(
    tasks: impl Iterator<Item = &'a Task> + Clone,
) -> BTreeSet<&'a str> {
    let mut pending: Vec<_> = tasks
        .clone()
        .filter(|t| t.cancelled)
        .map(|t| t.id.as_str())
        .collect();
    let mut blocked = BTreeSet::new();
    if pending.is_empty() {
        return blocked;
    }
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for t in tasks.filter(|t| !t.cancelled && t.accepted.is_none()) {
        for dependency in &t.work.depends {
            children.entry(dependency).or_default().push(&t.id);
        }
    }
    while let Some(parent) = pending.pop() {
        if let Some(ids) = children.remove(parent) {
            for id in ids {
                if blocked.insert(id) {
                    pending.push(id);
                }
            }
        }
    }
    blocked
}

/// Derive the hold from the current signed revision. Replaying old events
/// on a new peer must give the same answer without a local retry counter.
pub(super) fn problem(view: &View, objective: &Objective) -> Option<&'static str> {
    view.goal_problem(objective).or_else(|| {
        if !view.needs_plan(objective) {
            None
        } else if let Some(headline) = view.issue_title(objective) {
            prompts::issue_problem(headline, &view.spec)
        } else {
            let measured = view
                .goals
                .get(&objective.id)
                .is_some_and(|g| g.target.is_some());
            prompts::outline_problem(&objective.title, &view.spec, measured)
        }
    })
}

pub(super) fn can_plan(view: &View, objective: &Objective) -> bool {
    view.needs_plan(objective) && problem(view, objective).is_none()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalInput {
    pub expected: Id,
    pub persistent: bool,
    pub target: Option<MeasurementInput>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasurementInput {
    pub check: Id,
    pub comparison: Comparison,
    pub value: String,
}

pub(super) fn text_only_checks(spec: &ProjectSpec) -> impl Iterator<Item = &Id> {
    spec.checks
        .iter()
        .filter(|check| kithrail_project::text_only_workspace_check(check))
        .map(|check| &check.name)
}

/// Apply local recipe knowledge to new requests and revisions only. Older
/// signed goals must still replay so the owner can revise their targets.
pub(super) fn check_admission(goal: &Goal, spec: &ProjectSpec) -> Result<()> {
    goal.check(spec)?;
    if let Some(target) = &goal.target {
        ensure!(
            !text_only_checks(spec).any(|name| name == &target.check),
            "The built-in workspace check reports text. Remove the numeric target or choose a check that prints one number."
        );
    }
    Ok(())
}

impl GoalInput {
    pub(crate) fn resolve(self, spec: &ProjectSpec) -> Result<Option<Goal>> {
        ensure!(
            self.expected == digest(spec),
            "project changed. Review the current checks"
        );
        if !self.persistent && self.target.is_none() {
            return Ok(None);
        }
        let target = if let Some(request) = self.target {
            let recipe = spec
                .checks
                .iter()
                .find(|c| c.name == request.check)
                .context("unknown goal check")?;
            Some(Target {
                recipe: digest(recipe),
                check: request.check,
                comparison: request.comparison,
                value: request.value,
            })
        } else {
            None
        };
        let goal = Goal {
            persistent: self.persistent,
            target,
        };
        check_admission(&goal, spec)?;
        Ok(Some(goal))
    }
}

pub(super) fn objective(
    id: Id,
    revision: u32,
    title: String,
    priority: Priority,
    goal: Option<Goal>,
) -> Action {
    if let Some(goal) = goal {
        Action::Goal {
            id,
            revision,
            title,
            priority,
            goal,
        }
    } else {
        Action::Objective {
            id,
            revision,
            title,
            priority,
        }
    }
}

/// Recheck the signed binding and the completeness of every independent
/// evidence set before review, export, adoption or publication.
pub(super) fn verify_coverage(view: &View, c: &Candidate) -> Result<()> {
    let task = view.tasks.get(&c.task).context("unknown candidate task")?;
    if let Some(target) = view.final_target(task) {
        ensure!(
            c.measurement.as_ref() == Some(target),
            "missing final goal measurement"
        );
    }
    if let Some(target) = &c.measurement {
        target.check_recipe(&view.spec)?;
        for run in std::iter::once(&c.checks).chain(c.reviews.values().map(|r| &r.reruns)) {
            ensure!(
                run.iter().filter(|f| f.check == target.check).count() == 1,
                "each validation and review needs a single measurement of {}",
                target.check
            );
        }
    }
    Ok(())
}

pub(super) fn verify_report(view: &View, candidate: &Candidate, report: &Report) -> Result<()> {
    verify_report_on(&view.spec, candidate, report)
}

/// A carried draft may need an explanation of a failed measurement on its
/// original inputs. Live gates always pass the current view to verify_report.
pub(super) fn verify_report_on(
    spec: &ProjectSpec,
    candidate: &Candidate,
    report: &Report,
) -> Result<()> {
    report.verify(spec, &candidate.artifact)?;
    if let Some(target) = candidate
        .measurement
        .as_ref()
        .filter(|t| t.check == report.check)
    {
        target.check_recipe(spec)?;
        target.assess(&report.stdout)?;
    }
    Ok(())
}

/// Small projections only. The UI requests the actual encrypted report on
/// demand so a refresh never decrypts an entire history of check output.
#[derive(Serialize)]
pub(super) struct GoalStatus {
    phase: &'static str,
    problem: Option<&'static str>,
    completed: usize,
    tasks: usize,
    continuations: usize,
    candidate: Option<Id>,
    observations: Vec<Observation>,
}

/// Compact dashboards omit full review ballots and pending evidence for
/// unfocused candidates. Keep each link self-contained without reading a blob.
#[derive(Serialize)]
struct Observation {
    #[serde(flatten)]
    finding: Finding,
    reviewer: Option<Id>,
    available: bool,
}

pub(super) fn summaries(
    view: &View,
    states: &Map<State>,
    preferred: &Map<Id>,
    inputs: &workflow::Inputs,
) -> Map<GoalStatus> {
    view.objectives
        .iter()
        .filter_map(|(key, objective)| {
            let goal = view.goals.get(key);
            let problem = problem(view, objective);
            if goal.is_none() && problem.is_none() {
                return None;
            }
            let tasks: Vec<_> = view
                .tasks
                .values()
                .filter(|t| &t.objective == key && t.revision == objective.revision)
                .collect();
            let has = |state| tasks.iter().any(|t| states.get(&t.id) == Some(&state));
            let pending: Vec<_> = tasks.iter().filter(|t| t.accepted.is_none()).collect();
            let final_change = if goal.is_none_or(|g| g.target.is_none()) || problem.is_some() {
                None
            } else if pending.is_empty() {
                view.publication_order
                    .iter()
                    .rev()
                    .find(|id| tasks.iter().any(|t| t.accepted.as_ref() == Some(*id)))
            } else if let [last] = pending.as_slice() {
                preferred.get(&last.id).or_else(|| {
                    view.candidates
                        .values()
                        .filter(|c| {
                            c.task == last.id
                                && c.round == last.round
                                && c.spec == digest(&view.spec)
                                && !c.checks.is_empty()
                        })
                        .max_by_key(|c| (c.created, &c.id))
                        .map(|c| &c.id)
                })
            } else {
                None
            };
            let mut observations = vec![];
            if let Some(c) = final_change.and_then(|id| view.candidates.get(id))
                && let Some(target) = c.measurement.as_ref()
            {
                observations.extend(c.findings().filter(|(f, _)| f.check == target.check).map(
                    |(f, reviewer)| Observation {
                        finding: f.clone(),
                        reviewer: reviewer.cloned(),
                        available: inputs.contains(&f.proof),
                    },
                ));
            }
            let phase = if view.dismissed.contains(&objective.id) {
                "Dismissed"
            } else if problem.is_some() {
                "Revise goal"
            } else if tasks.iter().any(|t| t.cancelled) {
                "Incomplete"
            } else if objective.planned && !tasks.is_empty() && pending.is_empty() {
                "Completed"
            } else if view.paused {
                "Paused"
            } else if !objective.planned {
                "Planning"
            } else if has(State::Running) || has(State::Claimed) {
                // These states establish a lease, even on a disconnected peer.
                "Assigned"
            } else if has(State::Validation) {
                "Validation stage"
            } else if has(State::Review) {
                "In review"
            } else if has(State::Integration) {
                "Awaiting integration"
            } else if tasks.iter().any(|t| t.question.is_some()) {
                "Needs guidance"
            } else if has(State::Suspended) {
                // A worker can be interrupted before the first edit. A
                // signed suspension alone doesn't promise a resumable draft.
                if tasks
                    .iter()
                    .filter(|t| states.get(&t.id) == Some(&State::Suspended))
                    .all(|t| view.recovery(t).is_some())
                {
                    "Checkpoint saved"
                } else {
                    "Interrupted"
                }
            } else if has(State::Rejected) {
                "Correction needed"
            } else {
                "Queued"
            };
            Some((
                key.clone(),
                GoalStatus {
                    phase,
                    problem,
                    completed: tasks.len() - pending.len(),
                    tasks: tasks.len(),
                    continuations: tasks.iter().map(|t| view.continuations_used(t)).sum(),
                    candidate: final_change.cloned(),
                    observations,
                },
            ))
        })
        .collect()
}

#[derive(Serialize)]
pub(super) struct ResumeStatus {
    attempt: Id,
    used: usize,
    limit: usize,
    correction: bool,
    next_step: Option<String>,
}

/// Compact dashboard refreshes include only the recovery pointer. The
/// detailed task view can display the exact note from the previous agent.
pub(super) fn resumptions(
    view: &View,
    states: &Map<State>,
    compact: bool,
    focus: Option<&str>,
) -> Map<ResumeStatus> {
    view.recovery_points
        .keys()
        .filter_map(|key| {
            if !matches!(
                states.get(key),
                Some(
                    State::Ready
                        | State::Suspended
                        | State::Rejected
                        | State::Claimed
                        | State::Running
                )
            ) {
                return None;
            }
            let task = view.tasks.get(key)?;
            let previous = view.recovery(task)?;
            Some((
                key.clone(),
                ResumeStatus {
                    attempt: previous.id.clone(),
                    used: view.attempts_used(task),
                    limit: ROUND_LIMIT,
                    correction: view.correction(previous).is_some(),
                    next_step: if !compact || focus == Some(key) {
                        view.next_step(previous).map(str::to_owned)
                    } else {
                        None
                    },
                },
            ))
        })
        .collect()
}
