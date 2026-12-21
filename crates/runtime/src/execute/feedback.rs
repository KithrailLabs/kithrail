//! Bounded context for a corrective attempt. These are untrusted diagnostic
//! excerpts, never a transfer of evidence, authorship or review decisions.
use super::*;

impl Runtime {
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
                add(visual.evidence.chars().take(512).collect());
            }
            for vote in c
                .reviews
                .values()
                .filter(|vote| !vote.approve || vote.blocking)
            {
                add(vote.evidence.chars().take(512).collect());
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
        notes
    }
}
