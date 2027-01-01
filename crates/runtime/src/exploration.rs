//! Reservations belong to the in-process jobs. Only a durable, winning Start
//! changes the local balance. Restart abandons unstarted reservations along
//! with their workers. Neither a projected peer claim nor a replay pays twice.
use super::*;
use kithrail_scheduler::{
    DispatchRank,
    exploration::{self, Budget, Choice, Offers},
};
#[cfg(test)]
mod tests;

fn key(db: &Store, project: &str) -> Id {
    format!("exploration/v1/{}/{}", db.identity().id(), project)
}

#[derive(Default)]
pub(super) struct Pending(Map<(Id, Option<u64>)>);

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    budget: Budget,
    eligible_starts: u64,
    sampled_starts: u64,
    last_sampled_attempt: Option<Id>,
}

pub(super) struct Pick {
    pub index: usize,
    sample: Option<(u64, u32)>,
}

impl Pending {
    fn reserved(&self, project: &str) -> bool {
        self.0
            .values()
            .any(|(p, draw)| p == project && draw.is_some())
    }

    pub fn ticket(&self, db: &Store, project: &str) -> Result<Option<u64>> {
        if self.reserved(project) {
            return Ok(None);
        }
        Ok(db
            .local::<Ledger>(&key(db, project))?
            .unwrap_or_default()
            .budget
            .ticket())
    }

    pub fn preview(&self, db: &Store, view: &View) -> Result<(Option<u64>, Value)> {
        let ledger = db
            .local::<Ledger>(&key(db, &view.project))?
            .unwrap_or_default();
        let reserved = self.reserved(&view.project);
        let ticket = ledger.budget.ticket().filter(|_| !reserved);
        let summary = json!({
            "eligible_starts":ledger.eligible_starts,
            "sampled_starts":ledger.sampled_starts,
            "last_sampled_attempt":ledger.last_sampled_attempt,
            "ready":ticket.is_some(),
            "reserved":reserved
        });
        Ok((ticket, summary))
    }

    /// Focus and active-job filtering already selected this task. Do not
    /// move a provider across projects, tasks, or operation types.
    pub fn pick(
        &self,
        db: &Store,
        passes: &mut Map<Offers>,
        jobs: &[(DispatchRank, Job)],
        selected: usize,
    ) -> Result<Option<Pick>> {
        let job = &jobs[selected].1;
        let Operation::Implement { .. } = job.op else {
            return Ok(None);
        };
        let Some(pass) = passes.get_mut(&job.project) else {
            return Ok(None);
        };
        if pass.ticket().is_some() && pass.ticket() != self.ticket(db, &job.project)? {
            pass.defer();
        }
        let task = job.task_id()?;
        let candidates = jobs.iter().enumerate().filter_map(|(i, (_, j))| {
            (j.project == job.project
                && j.task.as_deref() == Some(task)
                && matches!(j.op, Operation::Implement { .. }))
            .then_some((i, j.agent.as_ref()?))
        });
        Ok(
            match pass.choose(task, candidates.clone().map(|(_, id)| id)) {
                None => None,
                Some(Choice::Ordinary) => Some(Pick {
                    index: selected,
                    sample: None,
                }),
                Some(Choice::Sample { ticket, bid }) => {
                    let index = candidates
                        .into_iter()
                        .find(|(_, id)| *id == &bid.agent)
                        .context("exploration author unavailable")?
                        .0;
                    Some(Pick {
                        index,
                        sample: Some((ticket, bid.score)),
                    })
                }
            },
        )
    }

    /// Call under the same dispatch lock as job admission.
    pub fn reserve(&mut self, pick: Pick, job: &mut Job) {
        let Operation::Implement { attempt, score } = &mut job.op else {
            unreachable!()
        };
        if let Some((_, sampled)) = pick.sample {
            *score = sampled;
        }
        self.0.insert(
            attempt.clone(),
            (job.project.clone(), pick.sample.map(|(ticket, _)| ticket)),
        );
    }

    pub fn release(&mut self, job: &Job) {
        if let Operation::Implement { attempt, .. } = &job.op {
            self.0.remove(attempt);
        }
    }
}

#[derive(Debug)]
struct Rerank;

impl std::fmt::Display for Rerank {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("assignment changed during claim arbitration")
    }
}

impl std::error::Error for Rerank {}

impl Runtime {
    pub(super) fn start_implementation(&self, job: &Job, attempt: &str) -> Result<bool> {
        let reservation = self.state.lock().exploration.0.get(attempt).cloned();
        let Some((project, ticket)) = reservation else {
            self.event(
                &job.project,
                Action::Start {
                    attempt: attempt.into(),
                },
            )?;
            return Ok(true);
        };
        ensure!(project == job.project, "wrong assignment project");
        let result = self.db.append_start_with_local(
            &project,
            attempt,
            &key(&self.db, &project),
            |view, ledger: &mut Ledger| {
                let at = now();
                let t = view
                    .tasks
                    .get(job.task_id()?)
                    .context("task no longer available")?;
                if job.token.is_cancelled()
                    || view
                        .active(&t.id, at)
                        .is_none_or(|a| a.id != attempt || job.agent.as_ref() != Some(&a.agent))
                    || view.state(t, at) != State::Claimed
                    || view.attempts_used(t) >= ROUND_LIMIT
                {
                    return Err(Rerank.into());
                }
                if exploration::fresh(view, t) {
                    if !ledger.budget.started(ticket) {
                        return Err(Rerank.into());
                    }
                    ledger.eligible_starts = ledger.eligible_starts.saturating_add(1);
                    if ticket.is_some() {
                        ledger.sampled_starts = ledger.sampled_starts.saturating_add(1);
                        ledger.last_sampled_attempt = Some(attempt.into());
                    }
                } else if ticket.is_some() {
                    return Err(Rerank.into());
                }
                Ok(())
            },
        );
        match result {
            Err(error) if error.is::<Rerank>() => return Ok(false),
            other => {
                other?;
            }
        }
        self.state.lock().exploration.release(job);
        self.bump(&project);
        Ok(true)
    }
}
