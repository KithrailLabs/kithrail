//! Bounded context for a corrective attempt. These are untrusted diagnostic
//! excerpts, never a transfer of evidence, authorship or review decisions.
use super::*;

const OBSERVATION_CHARS: usize = 512;

/// Keep the conclusion when a review first describes what already works.
/// This is a prompt excerpt only. Never change a vote or its signed evidence.
fn observation(evidence: &str) -> String {
    const OPENING: usize = 128;
    const GAP: &str = " […] ";
    let length = evidence.chars().count();
    if length <= OBSERVATION_CHARS {
        return evidence.to_owned();
    }
    let tail = OBSERVATION_CHARS - OPENING - GAP.chars().count();
    let mut excerpt: String = evidence.chars().take(OPENING).collect();
    excerpt.push_str(GAP);
    excerpt.extend(evidence.chars().skip(length - tail));
    excerpt
}

fn review_finding(evidence: &str) -> String {
    // A broker-added single-line citation can itself be 640 bytes. When
    // the note overflows, spend the space on the reviewer's observation.
    // Human visual findings have no automatic citation and bypass this step.
    if evidence.chars().nth(OBSERVATION_CHARS).is_some()
        && let Some((body, quote)) = evidence
            .strip_suffix('”')
            .and_then(|s| s.rsplit_once("\n\n“"))
        && !body.trim().is_empty()
        && !quote.contains(['\n', '\r'])
        && quote.len() <= 640
    {
        return observation(body);
    }
    observation(evidence)
}

/// The full provider error stays local. Only fixed broker diagnostics may
/// appear in a failure event or be relayed to a later author.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditProblem {
    NoChange,
    Repeated,
    InvalidFormat,
    InvalidScope,
}

impl EditProblem {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NoChange => {
                "The previous response made no source change. Change the behavior required by the request."
            }
            Self::Repeated => {
                "The previous response repeated an edit that failed a required check. Correct the code using the failed check."
            }
            Self::InvalidFormat => {
                "The previous response could not be decoded. Return both content and summary in the requested format."
            }
            Self::InvalidScope => {
                "The previous replacement did not fit the selected source. Preserve the signature and return only the requested code."
            }
        }
    }

    pub(crate) fn known(reason: &str) -> Option<Self> {
        [
            Self::NoChange,
            Self::Repeated,
            Self::InvalidFormat,
            Self::InvalidScope,
        ]
        .into_iter()
        .find(|p| p.message() == reason)
    }
}

impl std::fmt::Display for EditProblem {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.write_str(self.message())
    }
}
impl std::error::Error for EditProblem {}

impl Runtime {
    /// A different summary does not repair identical files. Only compare
    /// against this round's failed, locally verifiable mandatory checks.
    /// Reviewer preferences and moved inputs are deliberately excluded.
    pub(crate) fn repeated_failed_edit(&self, view: &View, task: &Task, edit: &ChangeSet) -> bool {
        if edit.task != task.id || edit.changes.is_empty() || !view.persistent(task) {
            return false;
        }
        view.candidates.values().any(|c| {
            c.task == task.id
                && c.round == task.round
                && c.spec == edit.spec
                && c.gate(view.epoch, &view.spec) == Gate::Failed
                && self
                    .load_change(view, c)
                    .is_ok_and(|old| old.bases == edit.bases && old.changes == edit.changes)
                && c.checks.iter().filter(|f| !f.passed).any(|f| {
                    let Ok(bytes) = self.db.get(&view.project, &f.proof) else {
                        return false;
                    };
                    let Ok(report) = serde_json::from_slice::<Report>(&bytes) else {
                        return false;
                    };
                    // Incomplete streams, timeouts and display failures may
                    // be transient. Let a fresh guest check those again.
                    report.check == f.check
                        && report.reviewer.is_none()
                        && !report.truncated
                        && (0..124).contains(&report.status)
                        && report
                            .bound_check(&view.spec, &c.artifact)
                            .is_ok_and(|check| !check.visual)
                        && report.verify(&view.spec, &c.artifact).is_err()
                })
        })
    }

    pub(crate) fn previous_findings(&self, view: &View, task: &Task) -> Vec<String> {
        let mut current = view
            .candidates
            .values()
            .filter(|c| {
                c.task == task.id
                    && c.round == task.round
                    && matches!(
                        c.gate(view.epoch, &view.spec),
                        Gate::Failed | Gate::Rejected
                    )
            })
            .collect::<Vec<_>>();
        // The map is keyed by a hash, not by creation time. Break ties
        // deterministically so peers assemble the same evidence ordering.
        current.sort_unstable_by(|a, b| (b.created, &b.id).cmp(&(a.created, &a.id)));
        let mut notes = Vec::new();
        let mut add = |note: String| {
            if notes.len() < 4 && !note.trim().is_empty() && !notes.contains(&note) {
                notes.push(note)
            }
        };
        for c in current.into_iter().take(3) {
            if let Some(visual) = c.visual.as_ref().filter(|record| !record.approve) {
                add(observation(&visual.evidence));
            }
            for vote in c
                .reviews
                .values()
                .filter(|vote| !vote.approve || vote.blocking)
            {
                add(review_finding(&vote.evidence));
            }
            for (finding, reviewer) in c.findings().filter(|(f, _)| !f.passed).take(4) {
                if finding.check == "scope" && view.spec.repos.is_empty() {
                    add(
                        "Write the finished text in your own words. Address the reader directly."
                            .into(),
                    );
                } else if let Ok(bytes) = self.db.get(&view.project, &finding.proof)
                    && let Ok(report) = serde_json::from_slice::<Report>(&bytes)
                    && report.check == finding.check
                    && report.reviewer.as_ref() == reviewer
                {
                    if let Some(text) = report.failure_excerpt(&view.spec, &c.artifact) {
                        add(text);
                    } else if report.verify(&view.spec, &c.artifact).is_ok()
                        && let Err(problem) = goals::verify_report(view, c, &report)
                    {
                        add(problem.to_string());
                    }
                }
            }
        }
        let spec = digest(&view.spec);
        if let Some(problem) = view
            .attempts
            .values()
            .filter(|a| {
                a.task == task.id
                    && a.round == task.round
                    && a.epoch == view.epoch
                    && a.failure.is_some()
                    && a.basis == spec
            })
            .max_by_key(|a| (a.updated, &a.id))
            .and_then(|a| a.failure.as_deref())
            .and_then(EditProblem::known)
        {
            add(problem.message().to_owned());
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_keeps_the_conclusion_even_with_a_long_source_citation() {
        let first = "Section 1 of 2. The new order is correct for equally old tasks. ";
        let last = "Section 2 of 2. A task waiting a day now loses its aging bonus.";
        let body = format!("{first}{}\n{last}", "駅".repeat(600));
        let note = format!("{body}\n\n“{}”", "+".repeat(640));
        let clipped = review_finding(&note);
        assert_eq!(clipped.chars().count(), 512);
        assert!(clipped.starts_with(first) && clipped.contains(" […] ") && clipped.ends_with(last));
        assert_eq!(
            review_finding(&format!("{last}\n\n“{}”", "+".repeat(640))),
            last
        );
        let short = format!("{last}\n\n“+ rank = age”");
        assert_eq!(review_finding(&short), short);
    }

    #[test]
    fn visual_observations_and_multiline_reports_keep_their_ending() {
        let exact = "🚉".repeat(512);
        assert_eq!(observation(&exact), exact);
        let visual = format!("{exact}\n\n“Missing station sign”");
        assert!(observation(&visual).ends_with("“Missing station sign”"));
        let multiline = format!("{exact}\n\n“Expected 3\nReceived 2”");
        assert!(review_finding(&multiline).ends_with("Expected 3\nReceived 2”"));
    }
}
