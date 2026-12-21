//! Goals survive model calls, node changes and interruptions. Only named
//! project checks can supply measurements. An agent never supplies a verdict.
use super::*;
use kithrail_isolation::Report;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalInput {
    pub expected: Id,
    pub persistent: bool,
    pub target: Option<MeasurementInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasurementInput {
    pub check: Id,
    pub comparison: Comparison,
    pub value: String,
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
        goal.check(spec)?;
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
    report.verify(&view.spec, &candidate.artifact)?;
    if let Some(target) = candidate
        .measurement
        .as_ref()
        .filter(|t| t.check == report.check)
    {
        target.check_recipe(&view.spec)?;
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
    view.goals
        .iter()
        .filter_map(|(key, goal)| {
            let objective = view.objectives.get(key)?;
            let tasks: Vec<_> = view
                .tasks
                .values()
                .filter(|t| &t.objective == key && t.revision == objective.revision)
                .collect();
            let has = |state| tasks.iter().any(|t| states.get(&t.id) == Some(&state));
            let pending: Vec<_> = tasks.iter().filter(|t| t.accepted.is_none()).collect();
            let problem = view.goal_problem(objective);
            let final_change = if goal.target.is_none() || problem.is_some() {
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
                "In progress"
            } else if has(State::Validation) {
                "Validating"
            } else if has(State::Review) {
                "In review"
            } else if has(State::Integration) {
                "Awaiting integration"
            } else if tasks.iter().any(|t| t.question.is_some()) {
                "Needs guidance"
            } else if has(State::Suspended) {
                "Checkpoint saved"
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
