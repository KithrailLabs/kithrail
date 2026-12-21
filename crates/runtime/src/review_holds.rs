//! A model that exhausts its evidence prompts should yield this candidate
//! to the next independent reviewer. No vote, text or failure crosses devices.
//! Dispatch, recovery and the local queue consult the same encrypted record.
use super::*;

#[derive(Default, Deserialize, Serialize)]
pub(super) struct ReviewHolds(Map<Map<Id>>);

impl ReviewHolds {
    fn key(project: &str) -> String {
        format!("review-holds/v1/{project}")
    }
    pub(super) fn read(db: &Store, project: &str) -> Result<Self> {
        Ok(db.local(&Self::key(project))?.unwrap_or_default())
    }
    pub(super) fn get(&self, candidate: &str, agent: &str) -> Option<&Id> {
        self.0.get(candidate)?.get(agent)
    }
    // Only a device operator can request another attempt. A stale confirmation
    // must never clear a hold from a later attempt.
    fn save(mut self, db: &Store, v: &View) -> Result<()> {
        self.0.retain(|candidate, agents| {
            !agents.is_empty()
                && v.candidates.get(candidate).is_some_and(|c| {
                    c.gate(v.epoch, &v.spec) == Gate::Review
                        && v.tasks
                            .get(&c.task)
                            .is_some_and(|t| t.round == c.round && !t.cancelled)
                })
        });
        let key = Self::key(&v.project);
        if self.0.is_empty() {
            db.remove_local(&key)
        } else {
            db.set_local(&key, &self)
        }
    }
}

impl Runtime {
    pub(super) fn hold_review(&self, job: &Job, candidate: &str) -> Result<()> {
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
        holds
            .0
            .entry(candidate.to_owned())
            .or_default()
            .insert(agent.to_owned(), id());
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
            .0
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
