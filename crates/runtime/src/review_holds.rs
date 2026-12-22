//! A model that exhausts its evidence prompts should yield this candidate
//! to the next independent reviewer. No vote, text or failure crosses devices.
//! Dispatch, recovery and the local queue consult the same encrypted record.
use super::*;
use prompts::ReviewProblem;

#[derive(Default)]
pub(super) struct ReviewHolds {
    tokens: Map<Map<Id>>,
    reasons: Map<ReviewProblem>,
}

impl ReviewHolds {
    fn key(project: &str) -> String {
        format!("review-holds/v1/{project}")
    }
    fn reasons_key(project: &str) -> String {
        format!("review-hold-reasons/v1/{project}")
    }
    pub(super) fn read(db: &Store, project: &str) -> Result<Self> {
        // Keep the original token map readable by older daemons. Match an
        // optional reason only to this exact attempt, never just the agent.
        let tokens: Map<Map<Id>> = db.local(&Self::key(project))?.unwrap_or_default();
        let mut result = Self {
            tokens,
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
    pub(super) fn explanation(&self, token: &str) -> String {
        let why = self.reasons.get(token).map_or_else(
            || "No independent evidence after the allowed prompts".into(),
            |reason| format!("Review held after the allowed prompts due to {reason}"),
        );
        format!("{why}. Waiting for another reviewer.")
    }
    // Only a device operator can request another attempt. A stale confirmation
    // must never clear a hold from a later attempt.
    fn save(mut self, db: &Store, v: &View) -> Result<()> {
        self.tokens.retain(|candidate, agents| {
            !agents.is_empty()
                && v.candidates.get(candidate).is_some_and(|c| {
                    c.gate(v.epoch, &v.spec) == Gate::Review
                        && v.tasks
                            .get(&c.task)
                            .is_some_and(|t| t.round == c.round && !t.cancelled)
                })
        });
        let key = Self::key(&v.project);
        let reasons = Self::reasons_key(&v.project);
        if self.tokens.is_empty() {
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
            ])
        }
    }
}

impl Runtime {
    pub(super) fn hold_review(
        &self,
        job: &Job,
        candidate: &str,
        reason: ReviewProblem,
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
        let token = id();
        holds.reasons.insert(token.clone(), reason);
        holds
            .tokens
            .entry(candidate.to_owned())
            .or_default()
            .insert(agent.to_owned(), token);
        holds.save(&self.db, &v)
    }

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
