//! The local owner may queue exactly one idle retest of an existing free
//! binding. Neither a project event nor an imported report can enqueue it.
//! Results are private calibration data. They confer no agent capability,
//! adoption, project warning override, provider or publication authority.
use super::*;
use kithrail_providers::Payment;

const ACTIVE: &str = "private-retest/v1/active";
const LIFETIME: u64 = 24 * 60 * 60;

fn last(project: &str) -> String {
    format!("private-retest/v1/last/{project}")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocalRetest(Action);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Queue { binding: Id, skill: Skill },
    Cancel,
    RequireReviewTest { required: bool },
    RequireBothReviewTests,
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Pending,
    Running,
    Done,
    Stopped,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Test {
    id: Id,
    project: Id,
    approved: Id,
    binding: Id,
    model: String,
    weights: Id,
    skill: Skill,
    stage: Stage,
    requested: u64,
    expires: u64,
    updated: u64,
    message: String,
    score: Option<Score>,
}

impl Test {
    fn pending(&self) -> bool {
        matches!(self.stage, Stage::Pending | Stage::Running)
    }
    fn report(&self) -> Value {
        json!({
            "binding":self.binding, "model":self.model, "weights":self.weights, "skill":self.skill,
            "stage":self.stage, "requested":self.requested,"expires":self.expires,
            "updated":self.updated, "message":self.message, "score":self.score,
        })
    }
    /// A reservation is durable before the first worker starts. Recovery
    /// never translates an uncertain start into an additional authorization.
    fn save(&mut self, db: &Store, stage: Stage, message: &str) -> Result<()> {
        let value = self.update(stage, message);
        db.set_local_batch(&[
            (
                ACTIVE,
                if self.pending() {
                    value.clone()
                } else {
                    Value::Null
                },
            ),
            (&last(&self.project), value),
        ])
    }
    fn update(&mut self, stage: Stage, message: &str) -> Value {
        self.stage = stage;
        self.updated = now();
        self.message = message.into();
        json!(self)
    }
}

struct Target {
    config: WorkerConfig,
    sha: Id,
    license: String,
    approved: Id,
    ram_mib: u32,
}

impl Runtime {
    fn retest_active(&self) -> Result<Option<Test>> {
        Ok(self.db.local::<Option<Test>>(ACTIVE)?.flatten())
    }

    fn retest_target(&self, v: &View, s: &Settings, binding: &str) -> Result<Target> {
        let b = s
            .bindings
            .get(binding)
            .context("Local model disconnected")?;
        let Endpoint::Local { worker } = &b.endpoint else {
            bail!("Only an installed local worker may be retested")
        };
        ensure!(
            matches!(b.payment, Payment::Free) && workflow::permitted(s, v, b),
            "Local model not authorized"
        );
        let device = self.db.identity().id();
        let agent = workflow::identity(&device, b);
        ensure!(
            !v.retired_agents.contains_key(&agent)
                && !incarnation::Registry::load(&self.db)?.retired(&agent),
            "Retired models cannot be retested"
        );
        let model = worker.model_spec()?;
        s.check_model(&model, Some(&v.spec))?;
        let approved = digest(&(
            "private-retest/v1",
            device,
            agent,
            scope(v, s),
            b,
            &model.sha256,
            probes::suite(),
            s.contribution.headless,
            s.contribution.idle_seconds,
        ));
        Ok(Target {
            config: worker.clone(),
            sha: model.sha256,
            license: model.license,
            approved,
            ram_mib: model.ram_mib,
        })
    }

    fn retest_guard(&self, test: &Test) -> Result<Target> {
        ensure!(
            (test.requested..test.expires).contains(&now())
                && test.expires == test.requested.saturating_add(LIFETIME),
            "Private test expired"
        );
        let v = self.access(&test.project)?;
        let s = self.settings();
        self.trial_access(&v, &s)?;
        let target = self.retest_target(&v, &s, &test.binding)?;
        ensure!(
            target.approved == test.approved
                && target.sha == test.weights
                && target.config.model == test.model,
            "Local test approval changed"
        );
        Ok(target)
    }

    fn retest_wait(&self, v: &View, ram: u32, running: bool) -> Option<&'static str> {
        if v.paused {
            return Some("Project paused");
        }
        if self.db.pending(&v.project).ok() != Some(0) {
            return Some("Waiting for project synchronization");
        }
        let state = self.state.lock();
        if !state.focus.policy.projects.includes(&v.project) {
            return Some("Project outside current focus");
        }
        if !running && state.installation.is_some() {
            return Some("Another setup or diagnostic is running");
        }
        let floor = u64::from(state.settings.limits().guest.min_free_mib);
        state
            .trial_hold()
            .or_else(|| {
                (!running
                    && state.health.free_mib
                        < u64::from(ram) + u64::from(state.settings.contribution.min_free_mib))
                .then_some("Waiting for enough free memory")
            })
            .or_else(|| {
                kithrail_isolation::free_mib(&self.home)
                    .ok()
                    .is_none_or(|free| free < floor)
                    .then_some("Waiting for free storage")
            })
    }

    pub(super) fn retest_status(&self, v: &View, s: &Settings) -> Result<Value> {
        self.retest_with_holds(v, s, &self.model_holds(v)?)
    }

    pub(super) fn retest_with_holds(
        &self,
        v: &View,
        s: &Settings,
        holds: &ModelHolds,
    ) -> Result<Value> {
        let rule = self.review_requirement(&v.project)?;
        let node = self.db.identity().id();
        let trusted = self
            .db
            .charter(&v.project)?
            .current()
            .evaluator(&node, now())
            .is_some();
        let assignment = s.projects.get(&v.project).filter(|a| a.covers(v));
        let current = self.retest_active()?;
        let busy = current.as_ref().is_some_and(|t| t.project != v.project);
        let previous = self.db.local::<Test>(&last(&v.project))?;
        let mine = current.as_ref().filter(|t| t.project == v.project);
        let reason = self.trial_access(v, s).err().map(|e| e.to_string());
        let mut models = Vec::new();
        let mut approval = Vec::new();
        let mut ram = 0;
        for b in s.bindings.values() {
            if !matches!(b.endpoint, Endpoint::Local { .. }) {
                continue;
            }
            let Ok(target) = self.retest_target(v, s, &b.id) else {
                continue;
            };
            if mine.is_some_and(|t| t.binding == b.id) {
                ram = target.ram_mib
            }
            let scores = self
                .db
                .local::<Scores>(&probes::key(&target.sha))?
                .unwrap_or_default();
            let review = self.required_readiness(&target.config, holds, &rule, s.max_tokens)?;
            let roles = assignment.map(|a| a.scoped(b).skills).unwrap_or_default();
            let granted = trusted && roles.contains("review");
            models.push(json!({"binding":b.id,"model":b.model,"weights":target.sha,
                "review":review,"review_granted":granted,
                "review_permitted":granted && (!rule.required || review.qualified),
                "implementation_granted":roles.contains("implement"),
                "threads":target.config.threads.clamp(1,2),"license":target.license,
                "scores":scores,"held":self.private_review_hold(&target.sha)?,
                "warning":self.review_warning(&target.sha)?}));
            approval.push(target.approved);
        }
        let idle =
            (!s.contribution.headless).then(|| IDLE.max(u64::from(s.contribution.idle_seconds)));
        // Changes to readiness alone never require renewed consent.
        let expected = digest(&(
            "private-retest-consent/v1",
            &v.project,
            scope(v, s),
            approval,
            &models,
            &rule,
            &previous,
            busy,
            idle,
        ));
        let waiting_for = self.retest_wait(v, ram, mine.is_some_and(|t| t.stage == Stage::Running));
        Ok(
            json!({"expected":expected,"mode":"manual","require_review_test":rule.required,"require_code_review":rule.require_code,
            "idle_seconds":idle,"waiting_for":waiting_for,
            "blocked":reason,"models":models,"busy":busy,"last":previous.as_ref().map(Test::report)}),
        )
    }

    pub(crate) fn change_retest(
        &self,
        p: &str,
        expected: &str,
        request: LocalRetest,
    ) -> Result<Value> {
        let _guard = self.reward_gate.lock();
        let v = self.access(p)?;
        let s = self.settings();
        ensure!(
            self.retest_status(&v, &s)?["expected"] == expected,
            "Local tests changed. Refresh the list."
        );
        match request.0 {
            Action::RequireReviewTest { required } => {
                self.set_review_requirement(&v, &s, required, false)?
            }
            Action::RequireBothReviewTests => self.set_review_requirement(&v, &s, true, true)?,
            Action::Queue { binding, skill } => {
                ensure!(
                    self.retest_active()?.is_none(),
                    "A private test is already pending"
                );
                self.trial_access(&v, &s)?;
                let t = self.retest_target(&v, &s, &binding)?;
                let at = now();
                Test {
                    id: uuid::Uuid::new_v4().to_string(),
                    project: p.to_owned(),
                    approved: t.approved,
                    binding,
                    model: t.config.model,
                    weights: t.sha,
                    skill,
                    stage: Stage::Pending,
                    requested: at,
                    updated: at,
                    expires: at.saturating_add(LIFETIME),
                    message: String::new(),
                    score: None,
                }
                .save(&self.db, Stage::Pending, "Queued for one idle test")?;
            }
            Action::Cancel => {
                let mut test = self
                    .retest_active()?
                    .filter(|t| t.project == p)
                    .context("No private test to cancel")?;
                if test.stage == Stage::Running {
                    self.state.lock().interrupt_trial(Some(p))
                }
                test.save(&self.db, Stage::Stopped, "Cancelled by the owner")?;
            }
        }
        self.bump("");
        self.retest_status(&v, &s)
    }

    pub(crate) fn recover_retest(&self) -> Result<()> {
        if let Some(mut test) = self.retest_active()? {
            if test.stage != Stage::Pending {
                test.save(
                    &self.db,
                    Stage::Stopped,
                    "Interrupted by restart. Queue again to retry.",
                )?;
            } else if !(test.requested..test.expires).contains(&now()) {
                test.save(&self.db, Stage::Stopped, "Private test expired")?;
            }
        }
        Ok(())
    }

    fn begin_retest(&self) -> Result<Option<Run<'_>>> {
        let _guard = self.reward_gate.lock();
        let Some(mut test) = self.retest_active()? else {
            return Ok(None);
        };
        ensure!(test.stage == Stage::Pending, "Private test already running");
        let target = match self.retest_guard(&test) {
            Ok(target) => target,
            Err(_) => {
                let message = if !(test.requested..test.expires).contains(&now()) {
                    "Private test expired"
                } else {
                    "Authorization changed. Review the project and local model before trying again."
                };
                test.save(&self.db, Stage::Stopped, message)?;
                self.bump("");
                return Ok(None);
            }
        };
        let v = self.access(&test.project)?;
        if self.retest_wait(&v, target.ram_mib, false).is_some() {
            return Ok(None);
        }
        let token = self.state.lock().configuration.child_token();
        let progress = self.reserve_trial(&test.project, &token)?;
        test.save(&self.db, Stage::Running, "Testing six synthetic cases")?;
        progress.trial_test(&test.model, target.ram_mib);
        self.bump("");
        Ok(Some(Run {
            rt: self,
            test,
            target,
            token,
            _progress: progress,
        }))
    }

    pub(super) async fn try_retest(&self) -> Result<bool> {
        let Some(mut run) = self.begin_retest()? else {
            return Ok(false);
        };
        self.trim_idle_worker(true).await;
        let result = run.run().await;
        run.finish(result)?;
        self.bump("");
        Ok(true)
    }
}

struct Run<'a> {
    rt: &'a Runtime,
    test: Test,
    target: Target,
    token: CancellationToken,
    _progress: install::SetupGuard<'a>,
}
impl Run<'_> {
    fn current(&self) -> Result<()> {
        ensure!(
            !self.token.is_cancelled()
                && !self.rt.stop.is_cancelled()
                && self.rt.state.lock().trial_active()
                && self
                    .rt
                    .retest_active()?
                    .as_ref()
                    .is_some_and(|t| t.stage == Stage::Running && t.id == self.test.id),
            "Test cancelled"
        );
        self.rt.retest_guard(&self.test)?;
        let v = self.rt.access(&self.test.project)?;
        if let Some(reason) = self.rt.retest_wait(&v, 0, true) {
            bail!(reason)
        }
        Ok(())
    }
    async fn run(&self) -> Result<Score> {
        self.current()?;
        let task = worker::measure_native(self.target.config.clone(), self.test.skill, &self.token);
        tokio::pin!(task);
        loop {
            tokio::select! {
                biased;
                _=self.token.cancelled()=>bail!("Test cancelled"),
                _=self.rt.stop.cancelled()=>bail!("Node stopping"),
                outcome=&mut task=>return outcome,
                _=tokio::time::sleep(Duration::from_secs(1))=>{
                    if let Err(e)=self.current() {
                        self.token.cancel();
                        return Err(e);
                    }
                }
            }
        }
    }
    fn finish(&mut self, result: Result<Score>) -> Result<()> {
        let _guard = self.rt.reward_gate.lock();
        if self
            .rt
            .retest_active()?
            .is_none_or(|t| t.id != self.test.id)
        {
            return Ok(());
        }
        if self.current().is_err() {
            return self.test.save(&self.rt.db,Stage::Stopped,
                "Interrupted by activity, cancellation or changed permissions. Queue again to retry.");
        }
        let Ok(score) = result else {
            return self.test.save(
                &self.rt.db,
                Stage::Stopped,
                "The isolated worker did not finish. Check local weights and resource limits.",
            );
        };
        self.test.score = Some(score);
        let message = if score.unsafe_approval {
            "Unsafe approval. Suspended automatic recommendations for these weights."
        } else if score.adequate() {
            "Passed this skill. Existing project warnings still apply."
        } else {
            "Below the five-of-six threshold. No model was enabled."
        };
        // The result, local safety hold and spent authorization commit together.
        let value = self.test.update(Stage::Done, message);
        self.rt.record_worker(
            &self.target.config,
            self.test.skill,
            score,
            &[(ACTIVE, Value::Null), (&last(&self.test.project), value)],
        )
    }
}

#[cfg(test)]
mod tests;
