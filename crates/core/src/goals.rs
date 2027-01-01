//! A goal belongs to one revision of an objective. It is never a provider
//! session, a new tool grant, or an allowance. A measurement can only narrow
//! the result of an existing project check.
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub const ROUND_LIMIT: usize = 3;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    AtMost,
    AtLeast,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub check: Id,
    pub comparison: Comparison,
    /// Decimal text avoids rounding differences in signed events.
    pub value: String,
    /// The check name alone would let a changed command inherit consent.
    pub recipe: Id,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub persistent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

// Accept a single decimal, without scientific notation, units, extra output,
// non-finite values or implicit truncation. 27 digits fit comfortably in i128.
fn decimal(value: &str) -> Option<i128> {
    let body = value.strip_prefix('-').unwrap_or(value);
    let (whole, fraction) = match body.split_once('.') {
        Some((w, f)) if !f.is_empty() => (w, f),
        Some(_) => return None,
        None => (body, ""),
    };
    if !(1..=18).contains(&whole.len())
        || fraction.len() > 9
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let n = whole.parse::<i128>().ok()? * 1_000_000_000
        + if fraction.is_empty() {
            0
        } else {
            fraction.parse::<i128>().ok()? * 10_i128.pow(9 - fraction.len() as u32)
        };
    Some(if value.starts_with('-') { -n } else { n })
}

impl Target {
    pub fn check_recipe(&self, spec: &ProjectSpec) -> Result<()> {
        let check = spec
            .checks
            .iter()
            .find(|c| c.name == self.check)
            .context("the goal check is missing")?;
        ensure!(digest(check) == self.recipe, "the goal check changed");
        ensure!(
            !check.visual && check.expected_stdout.is_none(),
            "choose a numeric check without a fixed output or visual capture"
        );
        ensure!(
            decimal(&self.value).is_some(),
            "enter a decimal with up to 18 whole digits and 9 fractional digits"
        );
        Ok(())
    }

    pub fn description(&self) -> String {
        let comparison = match self.comparison {
            Comparison::AtMost => "at most",
            Comparison::AtLeast => "at least",
        };
        format!(
            "{} must print one number, {comparison} {}",
            self.check, self.value
        )
    }

    /// Only call this on stdout from an authenticated, complete report.
    pub fn assess<'a>(&self, stdout: &'a str) -> Result<&'a str> {
        let value = stdout.trim_ascii();
        let reading = decimal(value).with_context(|| {
            format!(
                "{}. The check did not return a single decimal.",
                self.description()
            )
        })?;
        let bound = decimal(&self.value).context("invalid goal threshold")?;
        let passed = match self.comparison {
            Comparison::AtMost => reading <= bound,
            Comparison::AtLeast => reading >= bound,
        };
        ensure!(passed, "{}. Measured {value}.", self.description());
        Ok(value)
    }
}

impl Goal {
    pub fn check(&self, spec: &ProjectSpec) -> Result<()> {
        ensure!(
            !spec.repos.is_empty(),
            "draft continuation and numeric goals require a repository"
        );
        ensure!(
            self.persistent || self.target.is_some(),
            "empty goal policy"
        );
        if let Some(target) = &self.target {
            target.check_recipe(spec)?;
        }
        Ok(())
    }
}

/// Only needed during a full replay. A concurrent edit can sort before
/// the replacement claim without being an ancestor of it. Keep each writer's
/// valid draft versions until the epoch ends so that the vector clock, not
/// arrival order, selects the same source that the replacement saw.
#[derive(Default)]
pub struct DraftHistory {
    by_attempt: Map<AttemptHistory>,
}

struct AttemptHistory {
    writer: Id,
    // A closed version hides an older open draft at the same frontier.
    versions: Vec<(u64, Option<Attempt>)>,
}

impl DraftHistory {
    pub fn apply(
        &mut self,
        view: &mut View,
        id: &str,
        e: &Event,
        policy: &Policy,
        clock: &Map<u64>,
    ) -> Result<()> {
        let visible = self.by_attempt.values().filter_map(|history| {
            let seq = *clock.get(&history.writer)?;
            let n = history.versions.partition_point(|(s, _)| *s <= seq);
            history.versions[..n].last()?.1.as_ref()
        });
        let source = view.expired_draft(e, visible);
        view.apply_with_draft(id, e, policy, source)?;
        let key = match &e.action {
            Action::Claim { attempt, .. }
            | Action::Checkpoint { attempt, .. }
            | Action::Continue { attempt, .. }
            | Action::Handoff { attempt, .. }
            | Action::Failed { attempt, .. }
            | Action::Submit { attempt, .. } => attempt,
            _ => return Ok(()),
        };
        let a = &view.attempts[key];
        if a.artifact.is_some() && view.persistent(&view.tasks[&a.task]) {
            let history = self
                .by_attempt
                .entry(key.clone())
                .or_insert_with(|| AttemptHistory {
                    writer: e.author.clone(),
                    versions: Vec::new(),
                });
            let open = !a.suspended && a.failure.is_none() && a.result.is_none();
            history.versions.push((e.seq, open.then(|| a.clone())));
        }
        Ok(())
    }
}

impl View {
    /// Only a fresh claim can inherit an expired peer's exact saved bytes.
    /// Never mutate the original attempt or use receiver time during replay.
    pub(crate) fn expired_draft<'a>(
        &self,
        event: &Event,
        visible: impl Iterator<Item = &'a Attempt>,
    ) -> Option<Attempt> {
        let Action::Claim {
            task,
            attempt,
            basis: Some(basis),
            ..
        } = &event.action
        else {
            return None;
        };
        let t = self.tasks.get(task)?;
        if self.attempts.contains_key(attempt) || !self.persistent(t) {
            return None;
        }
        visible
            .filter(|a| {
                a.task == *task
                    && a.epoch == event.epoch
                    && a.round == t.round
                    && a.basis == basis.spec
                    && a.started
                    && a.until <= event.time
                    && a.updated < a.until
                    && !a.suspended
                    && a.failure.is_none()
                    && a.result.is_none()
                    && a.artifact.is_some()
                    && a.artifact != a.restored_draft
            })
            .max_by_key(|a| (a.until, a.score, std::cmp::Reverse(&a.id)))
            .cloned()
    }

    pub fn goal(&self, task: &Task) -> Option<&Goal> {
        if self.objectives.get(&task.objective)?.revision != task.revision {
            return None;
        }
        self.goals.get(&task.objective)
    }

    /// Earlier tasks can land independently. A repository publication changes
    /// the spec hash, forcing the last candidate to run on the combined inputs.
    pub fn final_target(&self, task: &Task) -> Option<&Target> {
        let target = self.goal(task)?.target.as_ref()?;
        self.tasks
            .values()
            .all(|other| {
                other.objective != task.objective
                    || other.revision != task.revision
                    || other.id == task.id
                    || other.accepted.is_some()
            })
            .then_some(target)
    }

    pub fn goal_problem(&self, objective: &Objective) -> Option<&'static str> {
        let goal = self.goals.get(&objective.id)?;
        if goal.check(&self.spec).is_err() {
            return Some("The project check changed. Revise this objective before continuing.");
        }
        if goal.target.is_some()
            && self.tasks.values().any(|t| {
                t.objective == objective.id
                    && t.revision == objective.revision
                    && (t.cancelled
                        || t.accepted
                            .as_ref()
                            .is_some_and(|id| !self.publication_order.contains(id)))
            })
        {
            return Some(
                "The combined inputs changed or a task was cancelled. Revise this objective.",
            );
        }
        None
    }

    pub fn persistent(&self, task: &Task) -> bool {
        self.goal(task).is_some_and(|g| g.persistent)
    }

    /// Only signed, continuous repository publication receipts can move a
    /// draft to another revision. A new grant, project edit, changed task or
    /// generated output always requires a new start.
    pub fn previous_inputs(&self, t: &Task, a: &Attempt) -> Option<ProjectSpec> {
        if !self.persistent(t)
            || t.work.risk != Risk::Routine
            || !self.spec.tools.is_empty()
            || a.task != t.id
            || a.round != t.round
            || a.epoch != self.epoch
            || a.basis.is_empty()
            || self.publication_order.is_empty()
            || a.result
                .as_ref()
                .and_then(|id| self.candidates.get(id))
                .is_some_and(|c| c.rebased_from.is_some())
        {
            return None;
        }
        let (original, changes) = self.publication_path(&a.basis).ok()?;
        (!changes.is_empty()).then_some(original)
    }

    /// A failed proposal becomes editable source, never a prevalidated result.
    pub fn correction(&self, a: &Attempt) -> Option<&Candidate> {
        let t = self.tasks.get(&a.task)?;
        let c = self.candidates.get(a.result.as_ref()?)?;
        (self.persistent(t)
            && c.task == t.id
            && c.round == t.round
            && c.attempt == a.id
            && c.epoch == self.epoch
            && c.spec == a.basis
            && !c.integrated()
            && !c.reopened
            && c.invalidated_by.is_none()
            && c.failed_evaluation())
        .then_some(c)
    }

    fn resumable(&self, t: &Task, a: &Attempt) -> bool {
        self.persistent(t)
            && a.task == t.id
            && a.round == t.round
            && a.epoch == self.epoch
            && (a.basis == digest(&self.spec) || self.previous_inputs(t, a).is_some())
            && (self.correction(a).is_some()
                // On interruption before a real edit, the previous source
                // still carries the next step, conflicts or rejected checks.
                || (a.artifact.is_some()
                    && a.artifact != a.restored_draft
                    && (a.suspended || a.failure.is_some())))
    }

    pub(crate) fn record_recovery(&mut self, action: &Action) {
        if self.goals.is_empty() {
            return;
        }
        // Once this claim has saved its own work (or stopped), its
        // predecessor no longer needs a separate retention reference.
        match action {
            Action::Checkpoint {
                attempt,
                artifact: Some(_),
                ..
            }
            | Action::Checkpoint {
                attempt,
                suspend: true,
                ..
            }
            | Action::Continue { attempt, .. }
            | Action::Handoff { attempt, .. }
            | Action::Submit { attempt, .. }
            | Action::Failed { attempt, .. } => {
                self.claim_drafts.remove(attempt);
            }
            _ => {}
        }
        let id = match action {
            Action::Validate { candidate, .. }
            | Action::Review { candidate, .. }
            | Action::RejectRepeatedCorrection { candidate, .. }
            | Action::VisualAssessment { candidate, .. } => &self.candidates[candidate].attempt,
            Action::Checkpoint {
                attempt,
                suspend: true,
                ..
            }
            | Action::Submit { attempt, .. }
            | Action::Failed { attempt, .. }
            | Action::Handoff { attempt, .. }
            | Action::Continue { attempt, .. } => attempt,
            _ => return,
        };
        let Some(a) = self.attempts.get(id) else {
            return;
        };
        let t = &self.tasks[&a.task];
        if !self.persistent(t) {
            return;
        }
        // A delayed pre-publication suspension cannot displace newer work.
        if a.basis != digest(&self.spec)
            && self.recovery(t).is_some_and(|old| {
                old.basis != a.basis
                    && self.publication_path(&a.basis).is_ok_and(|(_, changes)| {
                        old.basis == digest(&self.spec)
                            || changes.iter().any(|c| c.spec == old.basis)
                    })
            })
        {
            return;
        }
        if matches!(action, Action::Submit { .. }) {
            self.recovery_points.remove(&t.id);
        } else if self.resumable(t, a) {
            self.recovery_points.insert(t.id.clone(), id.clone());
        }
    }

    /// Use signed projection order rather than peer clocks. An interrupted
    /// attempt without edits does not displace the prior useful checkpoint.
    pub fn recovery(&self, t: &Task) -> Option<&Attempt> {
        let a = self.attempts.get(self.recovery_points.get(&t.id)?)?;
        self.resumable(t, a).then_some(a)
    }

    /// A worker may be interrupted immediately after opening a continuation.
    /// Keep the exact instruction as long as the draft itself is unchanged.
    pub fn next_step(&self, a: &Attempt) -> Option<&str> {
        self.continuations
            .iter()
            .rev()
            .filter_map(|id| self.attempts.get(id))
            .find(|old| {
                old.task == a.task
                    && old.round == a.round
                    && old.epoch == a.epoch
                    && old.basis == a.basis
                    && old.artifact == a.artifact
            })
            .and_then(|old| old.checkpoint.as_deref())
    }

    pub fn continuations_used(&self, task: &Task) -> usize {
        self.continuations
            .iter()
            .filter(|id| {
                self.attempts
                    .get(*id)
                    .is_some_and(|a| a.task == task.id && a.round == task.round)
            })
            .count()
    }

    /// Pausing for a resource limit is not a failed attempt. Persistent
    /// rounds keep their cap even if an unrelated publication moves the base.
    pub fn failed_attempts(&self, task: &Task) -> usize {
        let persistent = self.persistent(task);
        self.attempts
            .values()
            .filter(|a| {
                a.task == task.id
                    && a.round == task.round
                    && (a.failure.is_some()
                        || a.result.as_ref().is_some_and(|id| {
                            let c = &self.candidates[id];
                            if persistent {
                                c.failed_evaluation()
                            } else {
                                matches!(
                                    c.gate(self.epoch, &self.spec),
                                    Gate::Failed | Gate::Rejected
                                )
                            }
                        }))
            })
            .count()
    }

    pub fn attempts_used(&self, task: &Task) -> usize {
        self.failed_attempts(task) + self.continuations_used(task)
    }

    pub fn can_continue(&self, task: &Task, attempt: &str, artifact: &str) -> bool {
        self.persistent(task)
            && !self.paused
            && task.question.is_none()
            && !task.cancelled
            && task.accepted.is_none()
            && self.attempts_used(task) + 1 < ROUND_LIMIT
            && valid_hash(artifact)
            && !self.attempts.values().any(|old| {
                old.task == task.id
                    && old.round == task.round
                    && (old.restored_draft.as_deref() == Some(artifact)
                        || (old.id != attempt && old.artifact.as_deref() == Some(artifact)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measurements_use_exact_bounded_decimals() {
        let mut target = Target {
            check: "latency".into(),
            recipe: String::new(),
            comparison: Comparison::AtMost,
            value: "9007199254740993.000000001".into(),
        };
        assert!(target.assess("9007199254740993.000000002").is_err());
        assert!(target.assess("9007199254740993.000000001\n").is_ok());
        assert!(target.assess("0").is_ok());
        target.comparison = Comparison::AtLeast;
        target.value = "-0.2".into();
        assert!(target.assess("-0.20\n").is_ok());
        assert!(target.assess("-0.200000001").is_err());
        for bad in [
            "",
            " ",
            "-",
            "NaN",
            "Inf",
            "1e4",
            ".5",
            "1.",
            "1.0.1",
            "+2",
            "3 ms",
            "3\n4",
            "speed=22",
            "0.0000000001",
            "0000000000000000001",
            "0\u{0}",
            "１",
        ] {
            assert!(target.assess(bad).is_err(), "{bad:?}");
        }
    }
}
