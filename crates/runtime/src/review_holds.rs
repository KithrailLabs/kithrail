//! A reviewer that cannot read a whole change or exhausts its evidence
//! prompts yields to another reviewer. No vote, text or failure crosses devices.
//! Dispatch, recovery and the local queue consult the same encrypted record.
use super::*;
use kithrail_providers::{Binding, Payment};
use prompts::ReviewProblem;

// Only a typed, completed response from the dispatched subscription call
// carries this local receipt. Never derive it from model text or usage.
#[derive(Clone, Debug)]
pub(super) struct ReviewFormatReceipt(pub Id);

impl std::fmt::Display for ReviewFormatReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("completed subscription review had invalid output")
    }
}

/// Only completed, rejected answers spend an extra prompt. An interrupted
/// generation does not. Always re-evaluate every section from scratch.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SecondAttempts {
    layout: Id,
    problems: std::collections::BTreeMap<usize, ReviewProblem>,
}

impl SecondAttempts {
    pub(super) fn remaining(&self, limit: usize) -> usize {
        limit.saturating_sub(self.problems.len())
    }
    pub(super) fn previous(&self, index: usize) -> Option<ReviewProblem> {
        self.problems.get(&index).copied()
    }
    pub(super) fn remember(&mut self, index: usize, reason: ReviewProblem) {
        self.problems.insert(index, reason);
    }
}

// Preserve the original response strings on disk. A capacity hold never
// enters the model feedback path or consumes a second attempt.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum HoldReason {
    Capacity,
    #[serde(untagged)]
    Response(ReviewProblem),
}

impl From<ReviewProblem> for HoldReason {
    fn from(problem: ReviewProblem) -> Self {
        Self::Response(problem)
    }
}

// A successful isolated rerun can reveal how many sections the reviewer
// must read. Remember only the size, never a response or a partial vote.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct ReviewSize {
    section_bytes: usize,
    calls: u64,
}

#[derive(Default)]
pub(super) struct ReviewHolds {
    tokens: Map<Map<Id>>,
    reasons: Map<HoldReason>,
    pending: Map<Map<SecondAttempts>>,
    sizes: Map<Map<ReviewSize>>,
}

impl ReviewHolds {
    fn key(project: &str) -> String {
        format!("review-holds/v1/{project}")
    }
    fn reasons_key(project: &str) -> String {
        format!("review-hold-reasons/v1/{project}")
    }
    fn pending_key(project: &str) -> String {
        format!("review-second-attempts/v1/{project}")
    }
    fn sizes_key(project: &str) -> String {
        format!("review-included-calls/v1/{project}")
    }
    pub(super) fn read(db: &Store, project: &str) -> Result<Self> {
        // Keep the original token map readable by older daemons. Match an
        // optional reason only to this exact attempt, never just the agent.
        let tokens: Map<Map<Id>> = db.local(&Self::key(project))?.unwrap_or_default();
        let mut result = Self {
            tokens,
            pending: db.local(&Self::pending_key(project))?.unwrap_or_default(),
            sizes: db.local(&Self::sizes_key(project))?.unwrap_or_default(),
            ..Self::default()
        };
        if !result.tokens.is_empty() {
            let raw: Map<Value> = db.local(&Self::reasons_key(project))?.unwrap_or_default();
            for (token, value) in raw {
                if let Ok(reason) = serde_json::from_value(value) {
                    result.reasons.insert(token, reason);
                }
            }
        }
        Ok(result)
    }
    pub(super) fn get(&self, candidate: &str, agent: &str) -> Option<&Id> {
        self.tokens.get(candidate)?.get(agent)
    }
    pub(super) fn minimum(
        &self,
        candidate: &str,
        agent: &str,
        binding: &Binding,
        settings: &Settings,
    ) -> u64 {
        if !matches!(binding.payment, Payment::Included { .. }) {
            return 1;
        }
        // Changing the prompt budget can change the split. A reduced
        // generation limit must go through the normal capacity check.
        let bytes = execute::text_budget(binding, settings.max_tokens.min(1024)) / 2;
        self.sizes
            .get(candidate)
            .and_then(|rows| rows.get(agent))
            .filter(|r| {
                r.section_bytes == bytes
                    && (2..=u64::from(settings.max_generations)).contains(&r.calls)
            })
            .map_or(1, |r| r.calls)
    }
    pub(super) fn funded(
        &self,
        db: &Store,
        v: &View,
        candidate: &Candidate,
        agent: &str,
        binding: &Binding,
        settings: &Settings,
    ) -> bool {
        quote_for_minimum(
            db,
            binding,
            workflow::directed(v.tasks[&candidate.task].priority),
            workflow::review_scope(binding, &v.project, &candidate.id, agent).as_deref(),
            self.minimum(&candidate.id, agent, binding, settings),
        )
        .is_ok()
    }
    pub(super) fn second_attempts(
        &self,
        candidate: &str,
        agent: &str,
        sections: &[String],
    ) -> SecondAttempts {
        let layout = digest(&sections);
        self.pending
            .get(candidate)
            .and_then(|agents| agents.get(agent))
            .filter(|prior| prior.layout == layout)
            .cloned()
            .unwrap_or_else(|| SecondAttempts {
                layout,
                problems: Default::default(),
            })
    }
    pub(super) fn explanation(&self, token: &str) -> String {
        let why = match self.reasons.get(token) {
            Some(HoldReason::Capacity) => "The complete change exceeds this reviewer’s context or turn limit. Retry only with more capacity, or submit a smaller change".into(),
            Some(HoldReason::Response(reason)) => {
                format!("Review held after the allowed prompts due to {reason}")
            }
            None => "No independent evidence after the allowed prompts".into(),
        };
        format!("{why}. Waiting for another reviewer.")
    }
    fn save(mut self, db: &Store, v: &View) -> Result<()> {
        let active = |candidate: &str| {
            v.candidates.get(candidate).is_some_and(|c| {
                c.gate(v.epoch, &v.spec) == Gate::Review
                    && v.tasks
                        .get(&c.task)
                        .is_some_and(|t| t.round == c.round && !t.cancelled)
            })
        };
        self.tokens
            .retain(|candidate, agents| !agents.is_empty() && active(candidate));
        self.sizes.retain(|candidate, agents| {
            if !active(candidate) {
                return false;
            }
            let c = &v.candidates[candidate];
            agents.retain(|agent, _| !c.reviews.contains_key(agent));
            !agents.is_empty()
        });
        self.pending.retain(|candidate, agents| {
            if !active(candidate) {
                return false;
            }
            let c = &v.candidates[candidate];
            agents.retain(|agent, _| !c.reviews.contains_key(agent));
            !agents.is_empty()
        });
        let key = Self::key(&v.project);
        let reasons = Self::reasons_key(&v.project);
        let pending = Self::pending_key(&v.project);
        let sizes = Self::sizes_key(&v.project);
        if self.tokens.is_empty() && self.pending.is_empty() && self.sizes.is_empty() {
            db.remove_local(&pending)?;
            db.remove_local(&reasons)?;
            db.remove_local(&sizes)?;
            db.remove_local(&key)
        } else {
            let active = self
                .tokens
                .values()
                .flat_map(|rows| rows.values())
                .collect::<std::collections::BTreeSet<_>>();
            self.reasons.retain(|token, _| active.contains(token));
            db.set_local_batch(&[
                (&key, serde_json::to_value(self.tokens)?),
                (&reasons, serde_json::to_value(self.reasons)?),
                (&pending, serde_json::to_value(self.pending)?),
                (&sizes, serde_json::to_value(self.sizes)?),
            ])
        }
    }
}

impl Runtime {
    pub(super) fn remember_review_calls(
        &self,
        job: &Job,
        candidate: &str,
        section_bytes: usize,
        calls: u64,
    ) -> Result<()> {
        let agent = job.worker()?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        // Serialize with the same local holds and retry controls. A size
        // never blocks a vote permanently or needs a manual release.
        let _state = self.state.lock();
        let v = self.db.view(&job.project)?;
        ensure!(
            !job.token.is_cancelled() && !job.review_obsolete(&v),
            "review was interrupted"
        );
        let mut holds = ReviewHolds::read(&self.db, &job.project)?;
        let size = ReviewSize {
            section_bytes,
            calls,
        };
        let rows = holds.sizes.entry(candidate.to_owned()).or_default();
        if rows.get(agent) != Some(&size) {
            rows.insert(agent.to_owned(), size);
            holds.save(&self.db, &v)?;
        }
        Ok(())
    }

    pub(super) fn record_review_problem(
        &self,
        job: &Job,
        candidate: &str,
        reason: impl Into<HoldReason>,
        retry: Option<&SecondAttempts>,
        received: Option<ReviewFormatReceipt>,
    ) -> Result<()> {
        let reason = reason.into();
        ensure!(
            !matches!(reason, HoldReason::Capacity) || (retry.is_none() && received.is_none()),
            "a capacity hold cannot acknowledge a generation"
        );
        let agent = job.worker()?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        // Serialize this short read/modify/write with local retries, other
        // reviewers and revocation. Cancellations never consume a review.
        let state = self.state.lock();
        let v = self.db.view(&job.project)?;
        ensure!(
            !job.token.is_cancelled()
                && !self.stop.is_cancelled()
                && state
                    .offer
                    .as_ref()
                    .is_none_or(|o| o.covers(&v) && o.accepts(job))
                && job
                    .blocked(&state.execution_rules(), &state.health, now())
                    .is_none(),
            "review was interrupted"
        );
        let mut holds = ReviewHolds::read(&self.db, &job.project)?;
        if let Some(retry) = retry {
            holds
                .pending
                .entry(candidate.into())
                .or_default()
                .insert(agent.into(), retry.clone());
        } else {
            if let Some(agents) = holds.pending.get_mut(candidate) {
                agents.remove(agent);
            }
            let token = id();
            holds.reasons.insert(token.clone(), reason);
            holds
                .tokens
                .entry(candidate.to_owned())
                .or_default()
                .insert(agent.to_owned(), token);
        }
        holds.save(&self.db, &v)?;
        // If recording the correction or hold fails, keep the replay
        // barrier. A crash here safely leaves reconciliation to the owner.
        if let Some(ReviewFormatReceipt(nonce)) = received {
            let account = job
                .provider
                .as_ref()
                .and_then(|p| p.binding().payment.account())
                .context("missing review account")?;
            let work = job.included_scope().context("missing review scope")?;
            self.db.acknowledge_review_format(account, &work, &nonce)?;
        }
        Ok(())
    }

    // Only the device operator can release a hold. A stale confirmation
    // must never clear a hold from a later attempt.
    pub(super) fn retry_review(
        &self,
        project: &str,
        candidate: &str,
        agent: &str,
        expected: &str,
    ) -> Result<()> {
        let mut state = self.state.lock();
        let v = self.access(project)?;
        let key = format!("{project}/review/{candidate}/{agent}");
        ensure!(!state.jobs.contains_key(&key), "review is still finishing");
        let change = v.candidates.get(candidate).context("unknown candidate")?;
        let charter = self.db.charter(project)?;
        let policy = charter.current();
        let at = now();
        ensure!(
            policy.epoch == v.epoch
                && change.gate(v.epoch, &v.spec) == Gate::Review
                && v.tasks.get(&change.task).is_some_and(|task| {
                    workflow::active_candidate(task, change, || v.state(task, at))
                })
                && v.agents.get(agent).is_some_and(|a| {
                    a.node == self.db.identity().id()
                        && kithrail_scheduler::qualified_reviewer(&v, policy, change, agent, a, at)
                }),
            "expected an active candidate and a reviewer on this device"
        );
        let mut holds = ReviewHolds::read(&self.db, project)?;
        let agents = holds
            .tokens
            .get_mut(candidate)
            .context("no outstanding review hold")?;
        ensure!(
            agents.get(agent).is_some_and(|token| token == expected),
            "review hold changed"
        );
        agents.remove(agent);
        holds.save(&self.db, &v)?;
        // Keep provider, capacity, project and account restrictions in place.
        state.retry.remove(&key);
        drop(state);
        self.bump("");
        Ok(())
    }
}

#[test]
fn retry_limits_follow_only_the_exact_candidate_reviewer_and_sections() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(
        root.path().join("db"),
        kithrail_identity::Identity::generate(),
    )?;
    let mut holds = ReviewHolds::default();
    let parts = [
        "first private edit".to_owned(),
        "second private edit".to_owned(),
    ];
    let mut saved = holds.second_attempts("candidate", "agent", &parts);
    assert_eq!(saved.remaining(3), 3);
    saved.remember(1, ReviewProblem::FollowUp);
    holds
        .pending
        .entry("candidate".into())
        .or_default()
        .insert("agent".into(), saved);
    let payload = serde_json::to_value(&holds.pending)?;
    assert!(!payload.to_string().contains("private edit"));
    db.set_local_batch(&[(&ReviewHolds::pending_key("p"), payload)])?;
    let holds = ReviewHolds::read(&db, "p")?;
    let retry = holds.second_attempts("candidate", "agent", &parts);
    assert_eq!(retry.remaining(3), 2);
    assert_eq!(retry.previous(0), None);
    assert_eq!(retry.previous(1), Some(ReviewProblem::FollowUp));
    for fresh in [
        holds.second_attempts("other", "agent", &parts),
        holds.second_attempts("candidate", "other", &parts),
        holds.second_attempts("candidate", "agent", &parts[..1]),
        ReviewHolds::read(&db, "other")?.second_attempts("candidate", "agent", &parts),
    ] {
        assert_eq!(fresh.remaining(3), 3);
        assert_eq!(fresh.previous(1), None);
    }
    Ok(())
}

#[test]
fn legacy_holds_and_unknown_diagnostics_cannot_supply_a_new_retry_or_arbitrary_text() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let db = Store::open(
        root.path().join("db"),
        kithrail_identity::Identity::generate(),
    )?;
    let key = ReviewHolds::key("project");
    let reasons = ReviewHolds::reasons_key("project");
    db.set_local(&key, &json!({"candidate":{"agent":"attempt-one"}}))?;
    let message = || -> Result<String> {
        let holds = ReviewHolds::read(&db, "project")?;
        let token = holds.get("candidate", "agent").context("missing hold")?;
        Ok(holds.explanation(token))
    };
    let legacy = message()?;
    assert!(legacy.contains("No independent evidence"));
    db.set_local(&reasons, &json!({"attempt-one":ReviewProblem::CopiedCheck}))?;
    assert!(message()?.contains("copied test output"));
    db.set_local(&key, &json!({"candidate":{"agent":"attempt-two"}}))?;
    assert_eq!(message()?, legacy);
    assert_eq!(
        serde_json::to_value(HoldReason::from(ReviewProblem::CopiedCheck))?,
        json!("copied_check")
    );
    db.set_local(&reasons, &json!({"attempt-two":HoldReason::Capacity}))?;
    let held = message()?;
    assert!(held.contains("context") && held.contains("another reviewer"));
    assert!(!held.contains("allowed prompts"));
    db.set_local(&reasons, &json!({"attempt-two":"untrusted text"}))?;
    assert_eq!(message()?, legacy);
    assert_eq!(
        ReviewHolds::read(&db, "project")?
            .get("candidate", "agent")
            .unwrap(),
        "attempt-two"
    );
    assert!(ReviewHolds::read(&db, "other")?.tokens.is_empty());
    Ok(())
}
