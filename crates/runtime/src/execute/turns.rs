//! Protect the authorized turn budget from cyclic source lookups. Never pass
//! untrusted argument strings through the activity feed.
use super::*;

#[derive(Default)]
pub(super) struct Lookups {
    seen: BTreeSet<Id>,
    duplicate: u8,
}

impl Lookups {
    pub(super) fn repeated(
        &mut self,
        stage: Option<&str>,
        action: &str,
        path: &str,
        arguments: &str,
    ) -> bool {
        if !matches!(action, "read" | "search") {
            return false;
        }
        let normalized = if arguments.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str::<Value>(arguments).unwrap_or_else(|_| json!(arguments))
        };
        if !self
            .seen
            .insert(digest(&(stage, action, path, &normalized)))
        {
            self.duplicate = self.duplicate.saturating_add(1);
        }
        self.duplicate >= 2
    }
}

impl Runtime {
    pub(crate) fn progress_label(&self, job: &Job, label: impl Into<String>, tool: bool) {
        let mut state = self.state.lock();
        let p = state.progress.entry(job.key.clone()).or_default();
        p.step = Some(label.into());
        if tool {
            p.usage.tools = p.usage.tools.saturating_add(1);
        }
        self.revision.fetch_add(1, Ordering::AcqRel);
    }
    pub(super) fn tool_label(&self, job: &Job, action: &str) {
        self.progress_label(
            job,
            match action {
                "read" => "Read source",
                "search" => "Searched source",
                "stage" | "replace" => "Editing draft",
                "unstage" => "Restoring source",
                "check" => "Testing private draft",
                "tool" => "Using approved project tool",
                "submit" => "Checking proposed edits",
                "assist" => "Requesting help",
                _ => return,
            },
            !matches!(action, "submit" | "assist"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn equivalent_queries_repeat_only_on_the_same_revision() {
        let mut calls = Lookups::default();
        assert!(!calls.repeated(None, "read", "r/lib.rs", ""));
        assert!(!calls.repeated(None, "search", "r", r#"{"query":"seat","offset":0}"#));
        assert!(!calls.repeated(Some("staged"), "read", "r/lib.rs", "{}"));
        assert!(!calls.repeated(None, "read", "r/lib.rs", "{}"));
        assert!(!calls.repeated(None, "read", "r/lib.rs", r#"{"offset":100}"#));
        assert!(!calls.repeated(None, "search", "r", r#"{"query":"train","offset":0}"#));
        assert!(calls.repeated(None, "search", "r", r#"{ "offset":0,"query": "seat" }"#));
        assert!(!calls.repeated(None, "submit", "r", ""));
    }
}
