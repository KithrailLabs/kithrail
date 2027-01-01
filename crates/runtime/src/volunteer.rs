//! Short, explicitly scoped offers. An offer is held only by this daemon.
//! Persist a receipt for the owner, never permission to revive an offer.
use super::*;
use kithrail_inference::Contribution;
use kithrail_providers::Payment;
use std::time::Instant;

const LAST: &str = "last-compute-offer/v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputeRequest {
    pub project: Id,
    pub minutes: u16,
    pub cores: u16,
    #[serde(default)]
    pub review: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ComputePreview {
    request: ComputeRequest,
    spec: Id,
    epoch: u64,
    snapshot: Id,
    bytes: u64,
    inputs: Map<Vec<String>>,
    checks: Vec<String>,
    reviewers: Map<String>,
    model_mib: u64,
    guest: kithrail_isolation::Limits,
    cache_mib: u32,
    sync_mib: u32,
    idle_seconds: u32,
    utc_hours: Vec<u8>,
    expires: u64,
    approval: Id,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Summary {
    id: Id,
    project: Id,
    started: u64,
    until: u64,
    ended: Option<u64>,
    reason: Option<String>,
    checks: u32,
    reviews: u32,
    interrupted: u32,
    worker_seconds: u64,
    transfer_bytes: u64,
    last_candidate: Option<Id>,
}

#[derive(Clone)]
pub(super) struct Offer {
    scope: ComputePreview,
    summary: Summary,
    deadline: Instant,
    revision: CancellationToken,
}
impl Offer {
    fn active(&self, at: u64) -> bool {
        !self.revision.is_cancelled()
            && at >= self.summary.started
            && at < self.summary.until
            && Instant::now() < self.deadline
    }
    pub(super) fn covers(&self, v: &View) -> bool {
        self.summary.project == v.project
            && !v.paused
            && self.scope.epoch == v.epoch
            && self.scope.spec == digest(&v.spec)
            && v.snapshot
                .as_ref()
                .is_some_and(|s| self.scope.snapshot == digest(s))
    }
    pub(super) fn accepts(&self, job: &Job) -> bool {
        self.active(now())
            && job.project == self.summary.project
            && job.epoch == self.scope.epoch
            && job.spec == self.scope.spec
            && match &job.op {
                Operation::Validate { .. } | Operation::Reproduce { .. } => job.provider.is_none(),
                Operation::Review { .. } => job.provider.as_ref().is_some_and(|p| {
                    let b = p.binding();
                    matches!(&b.endpoint,Endpoint::Local{worker} if !worker.gpu)
                        && matches!(b.payment, Payment::Free)
                        && self.scope.reviewers.get(&b.id) == Some(&b.model)
                }),
                _ => false,
            }
    }
}

impl Inner {
    pub(super) fn cap_review_threads(&self, threads: u16) -> u16 {
        self.offer
            .as_ref()
            .map_or(threads, |offer| threads.min(offer.scope.request.cores))
    }
    pub(super) fn execution_rules(&self) -> Contribution {
        let mut rules = self.settings.contribution.clone();
        if let Some(offer) = &self.offer {
            rules.enabled = offer.active(now()) && !rules.enabled;
            rules.slots = 1;
            rules.idle_seconds = offer.scope.idle_seconds;
            rules.allow_battery = false;
            rules.headless = false;
        }
        rules
    }
    pub(super) fn dispatch_settings(&self) -> Settings {
        let mut settings = self.settings.clone();
        if let Some(offer) = &self.offer {
            settings.contribution = self.execution_rules();
            settings.projects.retain(|p, _| *p == offer.summary.project);
            if let Some(a) = settings.projects.get_mut(&offer.summary.project) {
                a.validation = true;
                a.discover = false;
                a.publication = None;
            }
            settings
                .bindings
                .retain(|id, _| offer.scope.reviewers.contains_key(id));
            if let Some(vm) = &mut settings.vm {
                vm.limits = offer.scope.guest.clone();
            }
        }
        settings
    }
    pub(super) fn close_offer(&mut self, db: &Store, reason: &str) -> Result<()> {
        let Some(mut offer) = self.offer.take() else {
            return Ok(());
        };
        self.configuration.cancel();
        self.configuration = CancellationToken::new();
        for job in self.jobs.values() {
            job.token.cancel();
            offer.summary.charge(job, self.progress.get(&job.key), true);
        }
        offer.summary.ended = Some(now());
        offer.summary.reason = Some(reason.to_owned());
        db.set_local(LAST, &offer.summary)
    }
    pub(super) fn finish_offered_job(&mut self, db: &Store, job: &Job, interrupted: bool) {
        if let Some(offer) = self.offer.as_mut() {
            offer
                .summary
                .charge(job, self.progress.get(&job.key), interrupted);
            if let Err(e) = db.set_local(LAST, &offer.summary) {
                tracing::warn!(%e,"Could not update volunteer activity");
            }
        }
    }
}

impl Summary {
    fn charge(&mut self, job: &Job, progress: Option<&Progress>, interrupted: bool) {
        let bytes = progress
            .and_then(|p| p.transfer.as_ref())
            .map_or(0, |t| t.status().used);
        self.transfer_bytes = self.transfer_bytes.saturating_add(bytes);
        self.worker_seconds = self
            .worker_seconds
            .saturating_add(now().saturating_sub(job.start));
        self.interrupted = self.interrupted.saturating_add(u32::from(interrupted));
    }
}

impl Runtime {
    fn compute_scope(
        &self,
        request: ComputeRequest,
    ) -> Result<(ComputePreview, CancellationToken)> {
        ensure!(
            (1..=1440).contains(&request.minutes),
            "choose 1 to 1440 minutes"
        );
        let p = &request.project;
        let v = self.access(p)?;
        let charter = self.db.charter(p)?;
        let node = self.db.identity().id();
        let policy = charter.current();
        let at = now();
        let grant = policy.execution_grant(&node, at)?;
        ensure!(
            grant.trusted && v.epoch == policy.epoch,
            "trusted execution access is required to sign checks"
        );
        ensure!(
            policy.evaluator(&node, at).is_some(),
            "this project requires an eligible operator for checks and reviews"
        );
        ensure!(
            !v.paused && self.db.pending(p)? == 0,
            "resume the project and finish synchronizing first"
        );
        let snapshot = v
            .snapshot
            .as_ref()
            .context("ask the project owner to share a signed snapshot")?;
        ensure!(
            snapshot.spec == digest(&v.spec) && workflow::Inputs::local(&self.db, &v)?.snapshot(&v),
            "wait for a complete snapshot of the current revision"
        );
        let (s, token) = {
            let state = self.state.lock();
            ensure!(
                state.offer.is_none()
                    && !state.settings.contribution.enabled
                    && state.jobs.is_empty()
                    && !state.testing_hardware(),
                "stop regular work and wait for running jobs to finish first"
            );
            ensure!(
                state.focus.policy.projects.includes(p),
                "current project focus excludes this project"
            );
            (state.settings.clone(), state.configuration.child_token())
        };
        s.require_current_installation()?;
        let a = s
            .projects
            .get(p)
            .context("enroll this project using replicated inputs first")?;
        ensure!(
            a.replicated_input && a.covers(&v) && v.spec.git_metadata.is_empty(),
            "offers use only an enrolled project with replicated inputs and no Git metadata"
        );
        let mut vm = s.vm.clone().context("configure a private guest first")?;
        ensure!(
            (1..=vm.limits.cores).contains(&request.cores),
            "choose a core count within this device's guest limit"
        );
        vm.limits.cores = request.cores;
        vm.limits.check()?;
        if let Some(issue) = doctor::guest_issue(&vm) {
            bail!("{issue}");
        }
        vm.require_compatible(&v.spec)?;
        if let Some(problem) = self.cargo_problem(&v)? {
            bail!("{problem}");
        }
        let mut reviewers = Map::new();
        let mut model_mib = 0;
        if request.review {
            for b in s.bindings.values() {
                if matches!(&b.endpoint, Endpoint::Local{worker} if !worker.gpu)
                    && matches!(b.payment, Payment::Free)
                    && workflow::permitted(&s, &v, b)
                    && a.scoped(b).skills.contains("review")
                    && self.check_review_dispatch(&v, b, s.max_tokens).is_ok()
                    && workflow::registered(&v, a, b, &workflow::identity(&node, b)).is_some()
                {
                    reviewers.insert(b.id.clone(), b.model.clone());
                    model_mib = model_mib.max(workflow::model_memory(b));
                }
            }
            ensure!(
                !reviewers.is_empty(),
                "connect an eligible CPU reviewer first or offer checks only"
            );
        }
        let mut scope = ComputePreview {
            spec: snapshot.spec.clone(),
            epoch: v.epoch,
            snapshot: digest(snapshot),
            bytes: snapshot.bytes,
            inputs: v
                .spec
                .repos
                .iter()
                .map(|r| (r.name.clone(), r.inputs.clone()))
                .collect(),
            checks: v.spec.checks.iter().map(|c| c.name.clone()).collect(),
            guest: vm.limits,
            idle_seconds: s.contribution.idle_seconds.max(600),
            utc_hours: s.contribution.utc_hours.clone(),
            expires: grant.expires,
            cache_mib: s.max_cache_mib,
            sync_mib: s.max_sync_mib,
            request,
            reviewers,
            model_mib,
            approval: Id::new(),
        };
        let prior = self.db.local::<Summary>(LAST)?.map(|x| x.id);
        scope.approval = digest(&("kithrail/compute-offer/v1", node, &scope, &s, prior));
        Ok((scope, token))
    }
    pub(super) fn preview_compute(&self, request: ComputeRequest) -> Result<Value> {
        Ok(json!(self.compute_scope(request)?.0))
    }
    pub(super) fn offer_compute(&self, request: ComputeRequest, approval: &str) -> Result<Value> {
        let (scope, token) = self.compute_scope(request)?;
        ensure!(
            scope.approval == approval,
            "this offer changed or was already used. Preview it again"
        );
        let mut state = self.state.lock();
        ensure!(
            !token.is_cancelled()
                && !self.stop.is_cancelled()
                && state.offer.is_none()
                && state.jobs.is_empty()
                && !state.testing_hardware(),
            "local setup changed. Preview the offer again"
        );
        let started = now();
        let mut until = started + u64::from(scope.request.minutes) * 60;
        if scope.expires != 0 {
            until = until.min(scope.expires);
        }
        ensure!(until > started, "execution grant expired");
        let summary = Summary {
            id: id(),
            project: scope.request.project.clone(),
            started,
            until,
            ..Default::default()
        };
        self.db.set_local(LAST, &summary)?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        state.offer = Some(Offer {
            scope,
            summary,
            deadline: Instant::now() + Duration::from_secs(until - started),
            revision: state.configuration.child_token(),
        });
        drop(state);
        self.bump("");
        self.offer_status()
    }
    pub(super) fn offer_status(&self) -> Result<Value> {
        let state = self.state.lock();
        if let Some(offer) = &state.offer {
            let rules = state.execution_rules();
            let at = now();
            let blocked = if state.fresh_reading(at) {
                rules.automatic_guest_blocked(&state.health, at, offer.scope.request.review)
            } else {
                Some(physical::WAITING_FOR_READING)
            };
            return Ok(
                json!({"active":offer.active(now()),"summary":offer.summary,"scope":offer.scope,"blocked":blocked}),
            );
        }
        Ok(json!({"active":false,"summary":self.db.local::<Summary>(LAST)?}))
    }
    pub(super) fn end_offer(&self, reason: &str) -> Result<()> {
        self.state.lock().close_offer(&self.db, reason)?;
        self.bump("");
        Ok(())
    }
    pub(super) fn recover_offer(&self) -> Result<()> {
        if let Some(mut previous) = self.db.local::<Summary>(LAST)?
            && previous.ended.is_none()
        {
            previous.ended = Some(now().min(previous.until));
            previous.reason = Some("Daemon stopped. A new offer is required.".into());
            self.db.set_local(LAST, &previous)?;
        }
        Ok(())
    }
    pub(super) fn expire_offer(&self) {
        let mut state = self.state.lock();
        if state.offer.as_ref().is_some_and(|o| !o.active(now())) {
            if let Err(e) = state.close_offer(&self.db, "Time expired or device settings changed") {
                tracing::warn!(%e,"Could not save final volunteer activity");
            }
            self.bump("");
        }
    }
    pub(super) fn check_offer_access(&self, p: &str) {
        let mut state = self.state.lock();
        if let Some(offer) = state.offer.as_ref()
            && offer.summary.project == p
            && !self.access(p).is_ok_and(|v| offer.covers(&v))
            && let Err(e) =
                state.close_offer(&self.db, "Project, membership or approved snapshot changed")
        {
            tracing::warn!(%e, "Could not save volunteer activity after policy change");
        }
    }
    /// Serialize the last cancellation check with Stop local work. Only
    /// completed validation and review events count, even if VM cleanup fails.
    pub(super) fn commit_check(&self, job: &Job, action: Action) -> Result<()> {
        self.commit_observation(job, action, None)
    }
    pub(super) fn commit_observation(
        &self,
        job: &Job,
        action: Action,
        note: Option<Note>,
    ) -> Result<()> {
        let v = self.db.view(&job.project)?;
        self.permitted(job, &v)?;
        let mut state = self.state.lock();
        ensure!(
            !job.token.is_cancelled()
                && !self.stop.is_cancelled()
                && state.fresh_reading(now())
                && state
                    .offer
                    .as_ref()
                    .is_none_or(|o| o.covers(&v) && o.accepts(job))
                && job
                    .blocked(&state.execution_rules(), &state.health, now())
                    .is_none(),
            "check interrupted before signing"
        );
        let (candidate, review) = match &action {
            Action::Validate { candidate, .. } | Action::Reproduce { candidate, .. } => {
                (candidate.clone(), false)
            }
            Action::Review { candidate, .. } => (candidate.clone(), true),
            _ => bail!("expected a check or review"),
        };
        if let Some(note) = note {
            self.db.append_decision(&job.project, action, note)?;
            self.bump(&job.project);
        } else {
            self.event(&job.project, action)?;
        }
        if let Some(offer) = &mut state.offer {
            offer.summary.last_candidate = Some(candidate);
            if review {
                offer.summary.reviews += 1;
            } else {
                offer.summary.checks += 1;
            }
            if let Err(e) = self.db.set_local(LAST, &offer.summary) {
                tracing::warn!(%e,"Could not save volunteer contribution");
            }
        }
        Ok(())
    }
}
