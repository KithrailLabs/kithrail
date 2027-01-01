//! Read-only reconciliation after a publisher disconnect, lost response or
//! interrupted dispatch. No model, guest, stage or merge is started here.
use super::*;
use kithrail_project::ChangeSet;
use kithrail_publisher::{Enrollment, Journal, Outcome};

struct Reader<'a> {
    rt: &'a Runtime,
    enrollment: &'a Enrollment,
    generation: &'a CancellationToken,
    changes: &'a ChangeSet,
    candidate: &'a Candidate,
}
impl Reader<'_> {
    fn authorized(&self) -> Result<View> {
        let rt = self.rt;
        let project = &self.enrollment.project;
        let v = rt.access(project)?;
        let policy = rt.db.charter(project)?;
        let node = rt.db.identity().id();
        let at = now();
        policy.current().execution_grant(&node, at)?;
        ensure!(
            !self.generation.is_cancelled()
                && !rt.stop.is_cancelled()
                && rt.receipt_allowed(project)
                && rt.db.pending(project)? == 0
                && rt.assigned(&v)?.publisher(&v) == Some(self.enrollment),
            "receipt inspection is no longer authorized"
        );
        self.enrollment.check(&node, &v, policy.current())?;
        Ok(v)
    }

    /// A confirmed closure releases a hold only. It cannot create a branch,
    /// merge, accept a change or transfer the failed candidate's approvals.
    async fn reconcile_failure(&self, v: &View) -> Result<()> {
        let rt = self.rt;
        let project = &v.project;
        let old = self.candidate;
        let (event, failure) = v
            .publication_failure
            .as_ref()
            .context("no signed failure")?;
        let charter = rt.db.charter(project)?;
        let policy = charter.current();
        let task = &v.tasks[&old.task];
        if v.ci_source(task).is_none() || task.question.is_some() {
            return Ok(());
        }
        ensure!(
            failure.candidate == old.id
                && failure.enrollment == digest(self.enrollment)
                && self
                    .enrollment
                    .repositories
                    .get(&failure.repo)
                    .is_some_and(|rules| rules.checks.values().any(|&id| id == failure.app_id)),
            "publisher enrollment or required check changed"
        );
        let node = rt.db.identity().id();
        let scope = |current: &View| -> Result<()> {
            self.enrollment.check(&node, current, policy)?;
            ensure!(
                !self.generation.is_cancelled()
                    && !rt.stop.is_cancelled()
                    && current.publication_failure == v.publication_failure
                    && current.project_control == v.project_control
                    && current.organization_control == v.organization_control,
                "correction changed during closure inspection"
            );
            Ok(())
        };
        scope(&self.authorized()?)?;
        // A peer may have submitted and even reviewed unchanged files before
        // receiving the comparison. Reject just that attempt, preserving the
        // signed votes, the failed stage and the existing round's retry cap.
        for retry in v.candidates.values().filter(|c| {
            c.task == old.task
                && c.round == task.round
                && c.changes == old.changes
                && c.staged.is_empty()
                && matches!(
                    c.gate(v.epoch, &v.spec),
                    Gate::Tests | Gate::Review | Gate::Visual | Gate::Permission | Gate::Approved
                )
        }) {
            let Ok(edit) = rt.load_change(v, retry) else {
                continue; // Signed records can arrive before the encrypted files.
            };
            if !execute::same_outputs(self.changes, &edit) {
                continue;
            }
            rt.verify(v, old)?;
            let compared = [old.artifact.clone(), retry.artifact.clone()];
            let note = Note {
                title: "Correction repeated files that failed CI".into(),
                text: execute::EditProblem::RepeatedCi.message().into(),
                evidence: compared.to_vec(),
                links: vec![
                    old.task.clone(),
                    old.id.clone(),
                    retry.id.clone(),
                    event.clone(),
                ],
                alternatives: vec![],
            };
            let action = Action::RejectRepeatedCorrection {
                failure: event.clone(),
                candidate: retry.id.clone(),
                compared,
            };
            scope(&self.authorized()?)?;
            rt.db.append_decision_if(project, action, note, |current| {
                scope(current)?;
                ensure!(
                    current
                        .candidates
                        .get(&retry.id)
                        .is_some_and(|c| digest(c) == digest(retry)),
                    "correction changed during file comparison"
                );
                Ok(())
            })?;
            rt.activity(project, execute::EditProblem::RepeatedCi.message(), true);
            rt.bump(project);
            rt.interrupt_obsolete(project);
            let updated = rt.access(project)?;
            rt.check_attempt_limit(&updated, &updated.tasks[&old.task]);
            rt.receipt_wake.notify_one();
            return Ok(());
        }
        let Ok(fresh) = v.approved_correction(policy, now()) else {
            rt.check_attempt_limit(v, task);
            return Ok(());
        };
        if !workflow::Inputs::local(&rt.db, v)?.candidate(v, fresh) {
            return Ok(());
        }
        let blockers = execute::blocking_ids(v, fresh)?;
        let check = |current: &View| -> Result<()> {
            scope(current)?;
            let selected = current.approved_correction(policy, now())?;
            ensure!(
                digest(selected) == digest(fresh)
                    && execute::blocking_ids(current, selected)? == blockers,
                "correction changed during closure inspection"
            );
            Ok(())
        };
        check(&self.authorized()?)?;
        rt.verify(v, old)?;
        rt.verify(v, fresh)?;
        let replacement = rt.load_change(v, fresh)?;
        ensure!(
            !execute::same_outputs(self.changes, &replacement),
            "the correction repeats the failed files"
        );
        let tree = rt.tree(v).await?;
        self.changes.compare(&tree)?;
        replacement.compare(&tree)?;
        #[cfg(not(test))]
        let remote = &kithrail_publisher::GitHub::receipt_reader(self.enrollment).await?;
        #[cfg(test)]
        let remote = rt
            .test_publisher
            .get()
            .context("private publisher fixture required")?;
        if !kithrail_publisher::verify_closed_set(remote, &v.spec, old, self.changes, failure)
            .await?
        {
            return Ok(());
        }
        check(&self.authorized()?)?;
        let action = Action::ConfirmClosed {
            candidate: old.id.clone(),
            failure: event.clone(),
            correction: fresh.id.clone(),
            closed: old.staged.clone(),
        };
        let note = Note {
            title: "Closed pull requests reconciled".into(),
            text: "The publisher confirmed every original pull request closed without a merge. The approved correction still needs its own publication checks.".into(),
            evidence: vec![old.artifact.clone(), fresh.artifact.clone()],
            alternatives: vec![],
            links: vec![old.task.clone(), old.id.clone(), fresh.id.clone(), event.clone()],
        };
        rt.db.append_decision_if(project, action, note, check)?;
        rt.activity(
            project,
            "Confirmed the original pull requests closed without a merge. Publication can resume.",
            false,
        );
        rt.bump(project);
        Ok(())
    }
}
impl Journal for Reader<'_> {
    fn confirm(&self) -> Result<()> {
        let rt = self.rt;
        let v = self.authorized()?;
        let policy = rt.db.charter(&v.project)?;
        let node = rt.db.identity().id();
        let current = kithrail_publisher::authorize(
            self.enrollment,
            &node,
            &v,
            policy.current(),
            &self.candidate.id,
            self.changes,
        )?;
        ensure!(
            current.staged.len() == current.changes.len()
                && current.staged.iter().all(|(repo, s)| self
                    .candidate
                    .staged
                    .get(repo)
                    .is_some_and(|expected| s.repo == expected.repo
                        && s.head == expected.head
                        && s.base == expected.base
                        && s.pr == expected.pr
                        && (expected.merge.is_none() || expected.merge == s.merge))),
            "staged publication changed"
        );
        rt.verify(&v, current)
    }
    fn record(&self, stage: &Stage) -> Result<()> {
        self.confirm()?;
        ensure!(
            stage.merge.is_some()
                && self
                    .candidate
                    .staged
                    .get(&stage.repo)
                    .is_some_and(|s| s.base == stage.base
                        && s.head == stage.head
                        && s.pr == stage.pr
                        && s.merge.is_none()),
            "only the previous pull request's merge receipt can be recorded"
        );
        self.rt.event(
            &self.enrollment.project,
            Action::Publication {
                candidate: self.candidate.id.clone(),
                stage: stage.clone(),
            },
        )?;
        Ok(())
    }
}

impl Runtime {
    pub(super) fn publication_lock(&self, project: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.publication_locks
            .lock()
            .entry(project.into())
            .or_default()
            .clone()
    }

    fn receipt_allowed(&self, project: &str) -> bool {
        let state = self.state.lock();
        state
            .settings
            .contribution
            .receipt_blocked(&state.health, now())
            .is_none()
            && state.offer.is_none()
            && state.focus.policy.projects.includes(project)
            && !state.testing_hardware()
    }

    pub(super) async fn recover_receipt(&self, project: &str) -> Result<bool> {
        let Ok(_lock) = self.publication_lock(project).try_lock_owned() else {
            return Ok(false);
        };
        if self.stop.is_cancelled() || !self.receipt_allowed(project) {
            return Ok(false);
        }
        let generation = self.state.lock().configuration.child_token();
        let v = self.access(project)?;
        let Some(c) = v.publishing() else {
            return Ok(false);
        };
        if c.staged.len() != c.changes.len() {
            return Ok(false);
        }
        let a = self.assigned(&v)?;
        let enrollment = a
            .publisher(&v)
            .context("no current publication enrollment")?;
        let changes = self.load_change(&v, c)?;
        let journal = Reader {
            rt: self,
            enrollment,
            generation: &generation,
            changes: &changes,
            candidate: c,
        };
        if v.publication_failure.is_some() {
            tokio::select! {
                _=generation.cancelled()=>return Ok(false),
                _=self.stop.cancelled()=>return Ok(false),
                result=tokio::time::timeout(Duration::from_secs(60), journal.reconcile_failure(&v))=>result??,
            }
            // No delivery receipt was recorded.
            return Ok(false);
        }
        journal.confirm()?;
        let query = async {
            #[cfg(not(test))]
            let remote = &kithrail_publisher::GitHub::receipt_reader(enrollment).await?;
            #[cfg(test)]
            let remote = self
                .test_publisher
                .get()
                .context("private publisher fixture required")?;
            kithrail_publisher::read_receipts(remote, &journal, &v, c, &changes).await
        };
        let result = tokio::select! {
            _=generation.cancelled()=>return Ok(false),
            _=self.stop.cancelled()=>return Ok(false),
            outcome=tokio::time::timeout(Duration::from_secs(60),query)=>outcome??,
        };
        let Outcome::Complete(receipts) = result else {
            return Ok(false);
        };
        journal.confirm()?;
        self.record_integration(
            &v,
            c,
            changes.summary,
            Action::Accept {
                candidate: c.id.clone(),
                receipts,
            },
        )?;
        Ok(true)
    }

    pub(super) async fn watch_receipts(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(90));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _=self.stop.cancelled()=>break,
                _=self.receipt_wake.notified()=>{},
                _=tick.tick()=>{},
            }
            let projects = self
                .state
                .lock()
                .settings
                .projects
                .iter()
                .filter(|(_, a)| a.publication.is_some())
                .map(|(p, _)| p.clone())
                .collect::<Vec<_>>();
            for project in projects {
                if self.stop.is_cancelled() {
                    return;
                }
                // An unavailable forge leaves the signed journal pending.
                // The ordinary publisher retries later under normal limits.
                match self.recover_receipt(&project).await {
                    Ok(true) => self.activity(
                        &project,
                        "Confirmed the previous merge without another write.",
                        false,
                    ),
                    Ok(false) => {}
                    Err(_) => tracing::debug!("publication receipt remains pending"),
                }
            }
        }
    }
}
