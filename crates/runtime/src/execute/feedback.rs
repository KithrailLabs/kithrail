//! Require a correction to change the reviewed files. The bounded excerpts
//! given to authors are untrusted diagnostics, never evidence or votes.
use super::*;

const OBSERVATION_CHARS: usize = 512;

/// Keep the conclusion when a review first describes what already works.
/// This is a prompt excerpt only. Never change a vote or its signed evidence.
fn observation(evidence: &str) -> String {
    excerpt(evidence, OBSERVATION_CHARS)
}

fn excerpt(evidence: &str, limit: usize) -> String {
    const GAP: &str = " […] ";
    let length = evidence.chars().count();
    if length <= limit {
        return evidence.to_owned();
    }
    if limit < 8 {
        return evidence.chars().take(limit).collect();
    }
    let opening = limit / 4;
    let tail = limit - opening - GAP.chars().count();
    let mut excerpt: String = evidence.chars().take(opening).collect();
    excerpt.push_str(GAP);
    excerpt.extend(evidence.chars().skip(length - tail));
    excerpt
}

/// The adapter checks the complete response against its schema before the
/// reviewer sees it. Only its typed rejection consumes an evidence attempt.
/// Propagate transport, permission, resource and cancellation failures intact.
pub(super) fn completed_review_problem(
    token: &CancellationToken,
    error: anyhow::Error,
) -> Result<ReviewProblem> {
    if !token.is_cancelled() && error.is::<kithrail_providers::InvalidOutput>() {
        Ok(ReviewProblem::Format)
    } else {
        Err(error)
    }
}

/// A successful rerun can still emit warnings. Keep the streams separate
/// and reserve part of the existing budget for each. Preserve a short
/// stream verbatim and give any spare space to the other one.
pub(super) fn review_outputs(stdout: &str, stderr: &str) -> (String, String) {
    const LIMIT: usize = 500;
    let available = LIMIT.saturating_sub(stdout.chars().count());
    let errors = stderr.chars().count().min(available.max(LIMIT / 3));
    (excerpt(stdout, LIMIT - errors), excerpt(stderr, errors))
}

/// Copy only failed diagnostics into the vote. A list of passing logs could
/// otherwise exceed the evidence byte limit and prevent a signed rejection.
/// All reruns are attached separately and remain available for inspection.
pub(super) fn blocked_checks(failures: &[String], total: usize) -> String {
    const MORE: &str = "\n[…] See the full rerun reports in Reviews.";
    let mut message = format!(
        "Independent reruns failed on {} of {total} checks.",
        failures.len()
    );
    for failure in failures {
        message.push('\n');
        message.push_str(failure);
        if message.len() > REVIEW_EVIDENCE_BYTES {
            truncate(&mut message, REVIEW_EVIDENCE_BYTES - MORE.len());
            message.push_str(MORE);
            break;
        }
    }
    message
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
    RepeatedCi,
    UnresolvedReview,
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
            Self::RepeatedCi => {
                "The files repeat the change that failed required CI. Reproduce the recorded failure and change the files. A different summary alone cannot fix it."
            }
            Self::UnresolvedReview => {
                "These files still have a blocking review. Resolve the finding in the files or ask for guidance if you disagree. A new description cannot resolve the finding."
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
            Self::RepeatedCi,
            Self::UnresolvedReview,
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

// A submission ID includes the attempt and its description. Two IDs can
// therefore name exactly the same edits. Compare the effective file outputs
// after validating both change sets against the same project and task.
type FileOutput<'a> = (&'a str, &'a str, bool, Option<&'a str>);
fn files(set: &ChangeSet) -> BTreeSet<FileOutput<'_>> {
    set.changes
        .iter()
        .map(|c| {
            (
                c.repo.as_str(),
                c.path.as_str(),
                c.data.is_some() && c.executable,
                c.data.as_deref(),
            )
        })
        .collect()
}

pub(crate) fn blockers<'a>(v: &'a View, t: &'a Task) -> impl Iterator<Item = &'a Candidate> {
    v.candidates.values().filter(|old| {
        old.task == t.id
            && old.round == t.round
            && (old.reviews.values().any(|r| r.blocking)
                || old.visual.as_ref().is_some_and(|r| !r.approve))
            && old.gate(v.epoch, &v.spec) == Gate::Rejected
    })
}

pub(crate) fn same_outputs(a: &ChangeSet, b: &ChangeSet) -> bool {
    a.bases == b.bases && files(a) == files(b)
}

fn pending(v: &View, c: &Candidate) -> bool {
    matches!(
        c.gate(v.epoch, &v.spec),
        Gate::Tests | Gate::Review | Gate::Visual | Gate::Permission | Gate::Approved
    )
}

/// A candidate ID binds the attempt, artifact and policy. Capture just the
/// signed blockers which would require another encrypted file comparison.
pub(crate) fn blocking_ids(v: &View, c: &Candidate) -> Result<BTreeSet<Id>> {
    let t = v.tasks.get(&c.task).context("unknown candidate task")?;
    ensure!(t.round == c.round, "task round changed during integration");
    Ok(blockers(v, t)
        .filter(|old| old.spec == c.spec && old.changes == c.changes)
        .map(|old| old.id.clone())
        .collect())
}

impl Runtime {
    /// Preserve a signed veto across attempts in the same round. An
    /// incomplete or dissenting nonblocking assessment is not a veto.
    /// A missing encrypted object cannot establish that a fix is different.
    pub(crate) fn check_reviewed_edit(&self, v: &View, t: &Task, edit: &ChangeSet) -> Result<()> {
        if edit.changes.is_empty() {
            return Ok(());
        }
        let repos = edit.repositories();
        if let Some(old) = v.ci_source(t)
            && old.changes == repos
            && same_outputs(&self.load_change(v, old)?, edit)
        {
            bail!(EditProblem::RepeatedCi);
        }
        let mut outputs = None;
        for previous in blockers(v, t).filter(|c| c.spec == edit.spec && c.changes == repos) {
            let old = self.load_change(v, previous).context(
                "cannot compare the earlier blocking review until its change is available",
            )?;
            if old.bases == edit.bases
                && old.changes.len() == edit.changes.len()
                && *outputs.get_or_insert_with(|| files(edit)) == files(&old)
            {
                bail!(EditProblem::UnresolvedReview);
            }
        }
        Ok(())
    }

    /// A peer can submit during a partition, before seeing the objection.
    /// Recheck on receipt and at each publication confirmation. Historical
    /// receipts never acquire a new verdict after publication or reopening.
    pub(crate) fn check_reviewed_candidate(&self, v: &View, c: &Candidate) -> Result<()> {
        if !c.changes.is_empty()
            && let Some(task) = v.tasks.get(&c.task)
            && task.round == c.round
            && (v
                .ci_source(task)
                .is_some_and(|old| old.changes == c.changes)
                || blockers(v, task).any(|old| old.spec == c.spec && old.changes == c.changes))
            && pending(v, c)
        {
            self.check_reviewed_edit(v, task, &self.load_change(v, c)?)?;
        }
        Ok(())
    }

    /// The other device may already have signed a duplicate. Retrying the
    /// same validation or publication cannot resolve that conflict. Keep
    /// unrelated tasks and distinct concurrent proposals eligible.
    pub(crate) fn explain_review_conflict(&self, v: &View, c: &Candidate) -> Result<()> {
        let task = &v.tasks[&c.task];
        if task.question.is_some() || task.round != c.round || v.paused {
            return Ok(());
        }
        let blocked = |other: &Candidate| {
            self.check_reviewed_candidate(v, other)
                .is_err_and(|e| e.downcast_ref() == Some(&EditProblem::UnresolvedReview))
        };
        // Only the selected winner can publish. A lower-ranked approval
        // cannot unblock a rejected winner without maintainer direction.
        let selected = v.winner(&c.task).is_some_and(|winner| winner.id == c.id);
        if blocked(c)
            && (selected
                || !v.candidates.values().any(|other| {
                    other.id != c.id
                        && other.task == c.task
                        && other.round == c.round
                        && pending(v, other)
                        && !blocked(other)
                }))
        {
            self.event(&v.project, Action::Question {
                task: c.task.clone(), round: c.round,
                text: format!("Proposal {} repeats files with an unresolved blocking review. Check the earlier finding and give guidance for a fresh round.", &c.id[..12])
            })?;
        }
        Ok(())
    }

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
                    .is_ok_and(|old| old.bases == edit.bases && files(&old) == files(edit))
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
        // A sibling may have landed between a rejection and the next turn.
        // Only the signed recovery point can supply historical diagnostics.
        // Reconstruct its own inputs and check its failure there. It stays
        // stale for every validation, review and publication decision.
        let prior = view.recovery(task).and_then(|attempt| {
            let candidate = view.correction(attempt)?;
            let original = view.previous_inputs(task, attempt)?;
            matches!(
                candidate.gate(view.epoch, &original),
                Gate::Failed | Gate::Rejected
            )
            .then_some((candidate, original))
        });
        let mut notes = Vec::new();
        let mut push = |note: String| {
            if notes.len() < 4 && !note.trim().is_empty() && !notes.contains(&note) {
                notes.push(note)
            }
        };
        let historical = prior.as_ref().map(|(c, spec)| (*c, spec, true));
        let live = current.into_iter().map(|c| (c, &view.spec, false));
        for (c, inputs, moved) in historical.into_iter().chain(live).take(3) {
            let mut add = |note: String| {
                if moved {
                    push(format!(
                        "Prior base only. Recheck on current inputs. {note}"
                    ));
                } else {
                    push(note);
                }
            };
            if c.repeated_ci.is_some() {
                add(EditProblem::RepeatedCi.message().into());
            }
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
                if finding.check == "scope" && inputs.repos.is_empty() {
                    add(
                        "Write the finished text in your own words. Address the reader directly."
                            .into(),
                    );
                } else if let Ok(bytes) = self.db.get(&view.project, &finding.proof)
                    && let Ok(report) = serde_json::from_slice::<Report>(&bytes)
                    && report.check == finding.check
                    && report.reviewer.as_ref() == reviewer
                {
                    if let Some(text) = report.failure_excerpt(inputs, &c.artifact) {
                        add(text);
                    } else if report.verify(inputs, &c.artifact).is_ok()
                        && let Err(problem) = goals::verify_report_on(inputs, c, &report)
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
            push(problem.message().to_owned());
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_completed_invalid_replies_consume_a_review_attempt() -> Result<()> {
        use kithrail_providers::InvalidOutput;
        let token = CancellationToken::new();
        let malformed = || {
            serde_json::from_str::<Value>("{")
                .context(InvalidOutput)
                .unwrap_err()
        };
        assert_eq!(
            completed_review_problem(&token, malformed())?,
            ReviewProblem::Format
        );

        // Even identical wording cannot turn an outage into a completed answer.
        let transport = std::io::Error::from(std::io::ErrorKind::BrokenPipe);
        let error = anyhow::Error::new(transport).context(InvalidOutput.to_string());
        let returned = completed_review_problem(&token, error).unwrap_err();
        assert_eq!(
            returned.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::BrokenPipe
        );

        // Preemption can race with parsing the final frame. Never record
        // the answer as a rejected review after the job was cancelled.
        token.cancel();
        assert!(
            completed_review_problem(&token, malformed())
                .unwrap_err()
                .is::<InvalidOutput>()
        );
        Ok(())
    }

    #[test]
    fn long_failed_runs_still_fit_a_signed_blocking_review() -> Result<()> {
        let title = "Restore equal age ordering in the work queue.";
        let work = issue_plan(title, &rules(title), &kithrail_project::example()?.0)?.remove(0);
        let failures = vec![format!("priority check exited 1\n{}", "🚉".repeat(700)); 6];
        let evidence = blocked_checks(&failures, 12);
        assert!(review_evidence(&work, &evidence));
        assert!(evidence.contains("6 of 12 checks.\npriority check exited 1"));
        assert!(evidence.ends_with("See the full rerun reports in Reviews."));
        let short = blocked_checks(&["Priority tie detected.".to_owned()], 2);
        assert!(short.ends_with("1 of 2 checks.\nPriority tie detected."));
        Ok(())
    }

    #[test]
    fn review_excerpts_keep_both_streams_under_one_limit() {
        let out = format!("First task\n{}\nAll checks finished", "英".repeat(700));
        let err = format!("First warning\n{}\nLast warning", "🚉".repeat(600));
        for (a, b) in [
            (out.as_str(), err.as_str()),
            (out.as_str(), "warn"),
            ("2", err.as_str()),
            ("", err.as_str()),
            (out.as_str(), ""),
        ] {
            let (x, y) = review_outputs(a, b);
            assert_eq!(x.chars().count() + y.chars().count(), 500);
            for (original, shown) in [(a, x), (b, y)] {
                if original.chars().count() <= 166 {
                    assert_eq!(shown, original);
                } else {
                    assert!(shown.contains(" […] "));
                    assert!(shown.starts_with(original.lines().next().unwrap()));
                    assert!(shown.ends_with(original.lines().next_back().unwrap()));
                }
            }
        }
        assert_eq!(review_outputs("200\n", ""), ("200\n".into(), String::new()));
        let exact = "🚉".repeat(499);
        assert_eq!(review_outputs(&exact, "x"), (exact, "x".into()));
    }

    #[test]
    fn compare_file_results_independently_of_submission_order() {
        let file = |path: &str, data: Option<&str>| kithrail_project::Change {
            repo: "source".into(),
            path: path.into(),
            before: Some("a".repeat(40)),
            executable: false,
            producer: None,
            data: data.map(|s| kithrail_protocol::b64(s.as_bytes())),
        };
        let original = ChangeSet {
            version: 1,
            spec: digest("spec"),
            task: "task".into(),
            bases: Default::default(),
            summary: "Add a departure and remove the duplicate.".into(),
            changes: vec![file("schedule", Some("10:30")), file("old", None)],
        };
        let mut retry = original.clone();
        retry.summary = "Updated departure times.".into();
        retry.changes.reverse();
        assert_eq!(files(&original), files(&retry));
        retry.changes[1].executable = true;
        assert_ne!(files(&original), files(&retry));
        retry.changes[1].executable = false;
        retry.changes[0].data = Some(String::new());
        assert_ne!(files(&original), files(&retry));
        retry.changes[0].data = None;
        retry.changes[0].repo = "consumer".into();
        assert_ne!(files(&original), files(&retry));
    }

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
