//! A model that exhausts its evidence prompts should yield this candidate
//! to the next independent reviewer. No vote, text or failure crosses devices.
//! Dispatch, recovery and the local queue consult the same encrypted record.
use super::*;
use prompts::ReviewProblem;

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

#[derive(Default)]
pub(super) struct ReviewHolds {
    tokens: Map<Map<Id>>,
    reasons: Map<ReviewProblem>,
    pending: Map<Map<SecondAttempts>>,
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
    pub(super) fn read(db: &Store, project: &str) -> Result<Self> {
        // Keep the original token map readable by older daemons. Match an
        // optional reason only to this exact attempt, never just the agent.
        let tokens: Map<Map<Id>> = db.local(&Self::key(project))?.unwrap_or_default();
        let mut result = Self {
            tokens,
            pending: db.local(&Self::pending_key(project))?.unwrap_or_default(),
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
        let why = self.reasons.get(token).map_or_else(
            || "No independent evidence after the allowed prompts".into(),
            |reason| format!("Review held after the allowed prompts due to {reason}"),
        );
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
        if self.tokens.is_empty() && self.pending.is_empty() {
            db.remove_local(&pending)?;
            db.remove_local(&reasons)?;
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
            ])
        }
    }
}

impl Runtime {
    pub(super) fn record_review_problem(
        &self,
        job: &Job,
        candidate: &str,
        reason: ReviewProblem,
        retry: Option<&SecondAttempts>,
    ) -> Result<()> {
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
            return holds.save(&self.db, &v);
        }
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
        holds.save(&self.db, &v)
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
        ensure!(
            v.agents
                .get(agent)
                .is_some_and(|a| a.node == self.db.identity().id())
                && v.candidates
                    .get(candidate)
                    .is_some_and(|c| c.gate(v.epoch, &v.spec) == Gate::Review),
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
