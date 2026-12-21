//! Machine-local authority. A replicated ProjectSpec cannot grant access to
//! paths, accounts, tools or CPU on this node by itself.
use super::*;
use kithrail_inference::Contribution;
use kithrail_isolation::Config;
use kithrail_project::Roots;
use kithrail_providers::{Binding, Endpoint, Payment};
use kithrail_publisher::Enrollment;
use kithrail_store::Exposure;
use std::collections::BTreeSet;

pub(crate) const MAX_BINDINGS: usize = 128;

/// What this installation can do on this project. A specialty is never an
/// input here. Keep the existing wire vocabulary so older peers can still
/// verify an operation against the signed agent and their own policy.
pub(super) fn text_access(documents: bool, compatible: bool, trusted: bool) -> BTreeSet<String> {
    let mut access = BTreeSet::from(["plan".into(), "classify".into(), "assist".into()]);
    if compatible {
        access.insert(if documents { "draft" } else { "implement" }.into());
        if trusted {
            access.insert("review".into());
        }
    }
    access
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub spec: ProjectSpec,
    #[serde(default)]
    pub roots: Roots,
    #[serde(default)]
    pub replicated_input: bool,
    /// This computer may independently execute required candidate checks.
    #[serde(default)]
    pub validation: bool,
    #[serde(default)]
    pub discover: bool,
    #[serde(default)]
    pub publication: Option<Enrollment>,
    /// Re-enabling or transferring publisher authority must never resurrect
    /// a previous local enrollment, even if the same node is designated again.
    #[serde(default)]
    pub publication_epoch: Option<u64>,
    /// Actual permissions per project. Old explicit restrictions remain in
    /// force until the owner connects the model for automatic matching.
    #[serde(default)]
    pub grants: Map<BTreeSet<String>>,
}
impl Assignment {
    pub fn new(spec: ProjectSpec) -> Self {
        Self {
            spec,
            roots: Roots::new(),
            replicated_input: false,
            validation: false,
            discover: false,
            publication: None,
            publication_epoch: None,
            grants: Map::new(),
        }
    }
    pub fn with_validation(mut self) -> Self {
        self.validation = true;
        self
    }
    fn discovery_granted(&self) -> bool {
        self.grants.values().any(|g| g.contains("discover"))
    }
    pub fn scoped(&self, b: &Binding) -> Binding {
        let mut local = b.clone();
        if let Some(allowed) = self.grants.get(&b.id) {
            local.skills = local.skills.intersection(allowed).cloned().collect();
        }
        if self.spec.repos.is_empty() && local.skills.contains("draft") {
            local.skills.insert("implement".into());
        }
        local
    }
    pub fn publisher(&self, v: &View) -> Option<&Enrollment> {
        self.publication
            .as_ref()
            .filter(|_| self.publication_epoch == Some(v.epoch))
    }
    pub fn covers(&self, v: &View) -> bool {
        if self.spec == v.spec {
            return true;
        }
        // Follow one continuous chain from the locally approved specification.
        // Picking individual per-repository receipts from unrelated past
        // specifications could combine commits that were never approved together.
        v.publication_path(&digest(&self.spec))
            .is_ok_and(|(base, _)| base == self.spec)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub contribution: Contribution,
    /// Read from independent, node-only authority. Generic settings updates may not change it.
    #[serde(skip)]
    pub allowed_model_licenses: ModelLicenses,
    pub vm: Option<Config>,
    pub bindings: Map<Binding>,
    pub projects: Map<Assignment>,
    pub max_generations: u16,
    pub max_tokens: u32,
    pub max_sync_mib: u32,
    pub max_cache_mib: u32,
    pub automatic_models: bool,
    pub model_download_mib: u32,
    pub guest_defaults: kithrail_isolation::Limits,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            contribution: Contribution::default(),
            allowed_model_licenses: ModelLicenses::default(),
            vm: None,
            bindings: Map::new(),
            projects: Map::new(),
            max_generations: 6,
            max_tokens: 4096,
            max_sync_mib: 512,
            max_cache_mib: 8192,
            automatic_models: false,
            model_download_mib: 0,
            guest_defaults: Default::default(),
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ResourceLimits {
    pub guest: kithrail_isolation::Limits,
    pub max_generations: u16,
    pub max_tokens: u32,
    pub max_sync_mib: u32,
    pub max_cache_mib: u32,
}
impl Settings {
    /// A reviewed upgrade can switch existing local workers together. It
    /// cannot enroll another model, issue a call or grant idle discovery.
    pub(crate) fn match_existing_local(&mut self, view: &View, trusted: bool) -> Result<()> {
        let p = &view.project;
        let assignment = self.projects.get(p).context("project is not enrolled")?;
        ensure!(
            !self.contribution.enabled
                && assignment.covers(view)
                && view.spec.allowed_providers.contains("local"),
            "automatic matching requires a paused node and current project access"
        );
        let compatible = self.vm.as_ref().is_some_and(|vm| vm.compatible(&view.spec))
            && (!assignment.replicated_input || view.spec.git_metadata.is_empty());
        let ordinary = text_access(view.spec.repos.is_empty(), compatible, trusted);
        let mut changed = 0;
        for (key, binding) in &mut self.bindings {
            if binding.disabled
                || !binding.projects.contains(p)
                || !matches!(binding.endpoint, Endpoint::Local { .. })
            {
                continue;
            }
            let mut access = ordinary.clone();
            if self.projects[p].discover
                && self.projects[p].scoped(binding).skills.contains("discover")
            {
                access.insert("discover".into());
            }
            // A legacy installation may predate per-project subsets.
            // Pin those other subsets before widening the device union.
            for other in binding.projects.iter().filter(|other| *other != p) {
                self.projects
                    .get_mut(other)
                    .context("missing project")?
                    .grants
                    .entry(key.clone())
                    .or_insert_with(|| binding.skills.clone());
            }
            binding.skills.extend(access.iter().cloned());
            self.projects
                .get_mut(p)
                .unwrap()
                .grants
                .insert(key.clone(), access);
            changed += 1;
        }
        ensure!(changed > 0, "no active local models on this project");
        Ok(())
    }

    pub fn limits(&self) -> ResourceLimits {
        ResourceLimits {
            guest: self
                .vm
                .as_ref()
                .map_or_else(|| self.guest_defaults.clone(), |vm| vm.limits.clone()),
            max_generations: self.max_generations,
            max_tokens: self.max_tokens,
            max_sync_mib: self.max_sync_mib,
            max_cache_mib: self.max_cache_mib,
        }
    }
    pub fn limits_hash(&self) -> Id {
        digest(&(&self.contribution, self.limits()))
    }
    pub fn validate(&self, db: &Store) -> Result<()> {
        let mut validated = self.clone();
        validated.attach_model_authority(db, None)?;
        validated.validate_change(db, None)
    }
    pub(crate) fn validate_change(&self, db: &Store, previous: Option<&Self>) -> Result<()> {
        self.contribution.check()?;
        if self.contribution.enabled {
            self.require_current_installation()?;
        }
        self.limits().guest.check()?;
        ensure!(
            (1..=20).contains(&self.max_generations)
                && (128..=8192).contains(&self.max_tokens)
                && self.bindings.len() <= MAX_BINDINGS
                && self.projects.len() <= 256,
            "invalid node limits"
        );
        if let Some(vm) = &self.vm {
            if previous
                .and_then(|s| s.vm.as_ref())
                .is_none_or(|old| digest(old) != digest(vm))
            {
                vm.check()?;
            }
            ensure!(
                vm.limits.cores > 0
                    && vm.limits.memory_mib >= 256
                    && vm.limits.seconds >= 5
                    && vm.limits.disk_mib >= 64
                    && !vm.diagnostics,
                "invalid or diagnostic guest configuration"
            );
        }
        for (p, assignment) in &self.projects {
            assignment.spec.check()?;
            for (id, skills) in &assignment.grants {
                let b = self
                    .bindings
                    .get(id)
                    .context("unknown model in a project grant")?;
                ensure!(
                    b.projects.contains(p) && skills.is_subset(&b.skills),
                    "unavailable capabilities in a project grant"
                );
            }
            // An unrelated expired enrollment must not block configuring a
            // different project. Dispatch independently revalidates every use.
            if previous
                .and_then(|s| s.projects.get(p))
                .is_some_and(|old| digest(old) == digest(assignment))
            {
                continue;
            }
            let v = db.view(p)?;
            let ch = db.charter(p)?;
            let node = db.identity().id();
            let at = now();
            let grant = ch.current().execution_grant(&node, at)?;
            ensure!(
                grant.trusted || !assignment.validation,
                "validation requires a trusted device"
            );
            // Keep an existing, dormant preference from interfering with
            // unrelated changes. A new authorization needs an eligible seat.
            if assignment.validation
                && !previous
                    .and_then(|s| s.projects.get(p))
                    .is_some_and(|old| old.validation && old.covers(&v))
            {
                ensure!(
                    ch.current().evaluator(&node, at).is_some(),
                    "validation requires an eligible operator for this project"
                );
            }
            ensure!(
                assignment.covers(&v),
                "the approved project specification is stale"
            );
            if assignment.replicated_input {
                ensure!(
                    assignment.roots.is_empty(),
                    "choose local or replicated materialization"
                );
            } else {
                ensure!(
                    v.spec
                        .repos
                        .iter()
                        .all(|r| assignment
                            .roots
                            .get(&r.name)
                            .is_some_and(|root| root.is_absolute()
                                && root.is_dir()
                                && !root.is_symlink())),
                    "missing authorized checkout"
                );
            }
            if assignment.publication.is_some() {
                assignment
                    .publisher(&v)
                    .context("publisher policy changed, inspect the enrollment again")?
                    .check(&db.identity().id(), &v, ch.current())?;
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut accounts = Map::new();
        for (key, b) in &self.bindings {
            ensure!(
                key == &b.id && ids.insert((b.endpoint.kind(), &b.model)),
                "duplicate provider-model identity"
            );
            if b.disabled {
                continue;
            }
            if previous
                .and_then(|s| s.bindings.get(key))
                .is_none_or(|old| digest(old) != digest(b))
            {
                b.check()?;
            }
            for p in &b.projects {
                let a = self
                    .projects
                    .get(p)
                    .context("provider lacks node assignment")?;
                ensure!(
                    a.spec.allowed_providers.contains(b.endpoint.kind()),
                    "provider not allowed by project"
                );
            }
            if let Some(account) = b.payment.account()
                && let Some(old) = accounts.insert(account.into(), &b.payment)
            {
                ensure!(
                    old == &b.payment,
                    "inconsistent billing policy on shared account"
                );
            }
            if let Endpoint::Local { worker } = &b.endpoint {
                ensure!(
                    worker.executable.is_absolute() && worker.weights.is_absolute(),
                    "local model needs absolute paths"
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn batch_limit(b: &Binding) -> Option<kithrail_store::BatchLimit> {
    let Payment::HardCap {
        ceiling_micros,
        calls_per_statement,
        ..
    } = b.payment
    else {
        return None;
    };
    (calls_per_statement > 1).then(|| kithrail_store::BatchLimit {
        authorization: digest(&json!({"provider":b.endpoint.kind(),"payment":b.payment})),
        calls: calls_per_statement,
        ceiling_micros,
    })
}

/// A unit is an owner-budgeted invocation. Metered work reserves the
/// entire residual provider ceiling, including between grouped calls.
/// A smaller local budget cannot make a larger external ceiling safe.
pub fn exposure(db: &Store, b: &Binding, urgent: bool) -> Result<Exposure> {
    Ok(quote(db, b, urgent)?.0)
}
pub(crate) fn quote(
    db: &Store,
    b: &Binding,
    urgent: bool,
) -> Result<(Exposure, kithrail_scheduler::Funding)> {
    use kithrail_scheduler::Funding;
    let at = now();
    b.payment.validate(b.endpoint.kind(), at)?;
    ensure!(
        !matches!(b.endpoint, Endpoint::Cursor { .. })
            || !matches!(b.payment, Payment::Included { .. })
            || kithrail_providers::cursor_first_party(&b.model),
        "this Cursor model is outside the included first-party list"
    );
    let Some(account) = b.payment.account() else {
        return Ok((Exposure::default(), Funding::LOCAL));
    };
    let ledger = db.allowance(account)?;
    let pressure = crate::providers::usage::window_pressure(db, b, &ledger, urgent, at)?;
    let mut cost = Exposure {
        units: 1,
        micros: 0,
    };
    let batch = batch_limit(b);
    if let Payment::HardCap { ceiling_micros, .. } = b.payment {
        ensure!(
            (batch.is_some() || ledger.outstanding.is_empty())
                && ceiling_micros <= ledger.cap_micros
                && ceiling_micros > ledger.billed_micros,
            "reconcile previous billing or establish a hard cap within budget"
        );
        cost.micros = ceiling_micros - ledger.billed_micros;
    }
    let window = ledger
        .reset
        .filter(|_| !ledger.estimated)
        .map(|end| (ledger.start, end));
    let mut funding = Funding::account(
        ledger.available(at, urgent).units,
        ledger.capacity,
        window,
        at,
        cost.micros != 0,
    );
    funding.scarcity = funding.scarcity.max(pressure);
    let mut check = ledger;
    if let Some(limit) = batch {
        let actual = db.local::<Value>(&format!("account-authorization/{account}"))?;
        ensure!(
            actual.as_ref().map(digest).as_ref() == Some(&limit.authorization),
            "the account owner must authorize grouped metered calls"
        );
        check.hold_batch(id(), cost.clone(), at, urgent, &limit)?;
    } else {
        check.hold(id(), cost.clone(), at, urgent)?;
    }
    Ok((cost, funding))
}

impl Runtime {
    pub fn settings(&self) -> Settings {
        self.state.lock().settings.clone()
    }
    pub fn configure(&self, settings: Settings) -> Result<()> {
        let revision = {
            let state = self.state.lock();
            for (p, a) in &settings.projects {
                if let Some(enrollment) = &a.publication {
                    ensure!(
                        state.settings.projects.get(p).is_some_and(|old| old
                            .publication
                            .as_ref()
                            .map(digest)
                            == Some(digest(enrollment))
                            && old.publication_epoch == a.publication_epoch),
                        "inspect and enable publisher access separately"
                    );
                }
            }
            state.configuration.child_token()
        };
        self.apply_settings(settings, Some(&revision))
    }
    pub(crate) fn apply_settings(
        &self,
        settings: Settings,
        expected: Option<&CancellationToken>,
    ) -> Result<()> {
        self.apply_account(settings, expected, None)
    }
    pub(crate) fn apply_account(
        &self,
        settings: Settings,
        expected: Option<&CancellationToken>,
        account: Option<(providers::Authorization, kithrail_store::Allowance)>,
    ) -> Result<()> {
        let (previous, prior) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        let mut settings = settings;
        settings.attach_model_authority(&self.db, Some(&self.home))?;
        settings.validate_change(&self.db, Some(&previous))?;
        let adapters = adapters(&settings)?;
        let login = self.sign_in.lock();
        ensure!(
            login.is_none()
                || !settings
                    .bindings
                    .values()
                    .any(|b| b.endpoint.kind() == "codex"),
            "finish changing your Codex account first"
        );
        let mut inner = self.state.lock();
        ensure!(
            inner.offer.is_none(),
            "end the temporary compute offer before changing device settings"
        );
        ensure!(
            !prior.is_cancelled() && expected.is_none_or(|token| !token.is_cancelled()),
            "node settings changed during setup"
        );
        if let Some((authorization, ledger)) = account {
            let alias = authorization
                .payment
                .account()
                .context("account required")?;
            ensure!(
                login.is_none() || alias != "codex-included",
                "sign-in pending"
            );
            self.db
                .configure_account(alias, ledger, &authorization, &settings)?;
        } else {
            self.db.set_local("settings", &settings)?;
        }
        self.db
            .set_cache_limit(u64::from(settings.max_cache_mib) * 1048576);
        self.db.set_disk_floor(settings.limits().guest.min_free_mib);
        inner.configuration.cancel();
        self.sources.clear();
        inner.configuration = CancellationToken::new();
        for job in inner.jobs.values() {
            job.token.cancel();
        }
        inner.settings = settings;
        inner.adapters = adapters;
        inner.retry.clear();
        drop(inner);
        drop(login);
        self.bump("");
        Ok(())
    }
    /// Reductions in authority must work even when an old checkout has
    /// disappeared, a payment window closed or the membership was revoked.
    /// Other projects may keep running on the same model.
    pub fn detach(&self, project: &str, binding: Option<&str>) -> Result<()> {
        let mut state = self.state.lock();
        state.close_offer(&self.db, "Local access withdrawn")?;
        let mut updated = state.settings.clone();
        ensure!(
            updated.projects.contains_key(project),
            "not assigned on this computer"
        );
        let ids: Vec<_> = updated
            .bindings
            .iter()
            .filter(|(id, b)| b.projects.contains(project) && binding.is_none_or(|key| key == **id))
            .map(|(key, _)| key.clone())
            .collect();
        ensure!(
            binding.is_none() || !ids.is_empty(),
            "model is not assigned to this project"
        );
        let mut removed = vec![];
        let node = self.db.identity().id();
        for id in &ids {
            let b = updated.bindings.get_mut(id).unwrap();
            removed.push(workflow::identity(&node, b));
            b.projects.remove(project);
            if b.projects.is_empty() {
                updated.bindings.remove(id);
            }
            updated.projects.get_mut(project).unwrap().grants.remove(id);
        }
        if binding.is_none() {
            updated.projects.remove(project);
        } else if let Some(a) = updated.projects.get_mut(project)
            && state.settings.projects[project].discovery_granted()
            && !a.discovery_granted()
        {
            a.discover = false;
        }
        let mut grants = trials::grants(&self.db)?;
        grants.remove(project);
        self.db.set_local_batch(&[
            ("settings", json!(updated)),
            (trials::GRANTS, json!(grants)),
        ])?;
        state.configuration.cancel();
        self.sources.clear();
        state.configuration = CancellationToken::new();
        for job in state
            .jobs
            .values()
            .filter(|j| j.project == project && binding.is_none_or(|id| j.binding_id() == Some(id)))
        {
            job.token.cancel();
        }
        for id in ids {
            state.adapters.remove(&id);
            if let Some(b) = updated.bindings.get(&id)
                && !b.disabled
                && let Ok(adapter) = kithrail_providers::Adapter::new(b.clone())
            {
                state.adapters.insert(id, Arc::new(adapter));
            } else {
                state.available.remove(&id);
            }
        }
        state.settings = updated;
        state
            .retry
            .retain(|key, _| !key.starts_with(&format!("{project}/")));
        drop(state);
        // The local revocation is authoritative. Projection updates are
        // best effort when the peer no longer holds a membership.
        if let Ok(view) = self.db.view(project) {
            for id in removed {
                if let Some(mut agent) = view.agents.get(&id).cloned() {
                    agent.capabilities.clear();
                    let _ = self.event(project, Action::Profile { agent });
                }
            }
        }
        self.bump("");
        Ok(())
    }
    pub fn stop_local(&self) -> Result<()> {
        self.cancel_login();
        let mut state = self.state.lock();
        state.configuration.cancel();
        self.sources.clear();
        state.configuration = CancellationToken::new();
        state.settings.contribution.enabled = false;
        let offer_result = state.close_offer(&self.db, "Stopped by device owner");
        for job in state.jobs.values() {
            job.token.cancel();
        }
        self.db.set_local("settings", &state.settings)?;
        let adapters = state.adapters.values().cloned().collect::<Vec<_>>();
        drop(state);
        for adapter in adapters {
            tokio::spawn(async move {
                adapter.unload().await;
            });
        }
        self.bump("");
        offer_result
    }
    pub(crate) fn assigned(&self, v: &View) -> Result<Assignment> {
        let a = self
            .state
            .lock()
            .settings
            .projects
            .get(&v.project)
            .cloned()
            .context("not enrolled on this computer")?;
        ensure!(a.covers(v), "project permissions have changed");
        Ok(a)
    }
    pub fn enable_assignment(&self, project: &str, roots: Roots, replicated: bool) -> Result<()> {
        let mut settings = self.settings();
        let mut a = Assignment::new(self.db.view(project)?.spec);
        a.roots = roots;
        a.replicated_input = replicated;
        if let Some(current) = settings.projects.get(project) {
            ensure!(
                current.publication.is_none(),
                "edit publisher enrollment in node settings"
            );
            a.grants = current.grants.clone();
            a.discover = current.discover;
            a.validation = current.validation && current.spec == a.spec;
        }
        settings.projects.insert(project.into(), a);
        self.configure(settings)
    }
}
pub(crate) fn adapters(settings: &Settings) -> Result<Map<Arc<dyn Provider>>> {
    let mut result = Map::<Arc<dyn Provider>>::new();
    for (id, b) in &settings.bindings {
        if !b.disabled && b.payment.validate(b.endpoint.kind(), now()).is_ok() {
            result.insert(
                id.clone(),
                Arc::new(kithrail_providers::Adapter::new(b.clone())?),
            );
        }
    }
    Ok(result)
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct LocalSetup {
    pub model: Option<String>,
    /// Compatibility with older clients that authorized only a subset.
    pub skills: BTreeSet<String>,
    /// Idle proposals need separate permission, even on a trusted device.
    pub discover: Option<bool>,
    pub quota_mib: u32,
    pub gpu: Option<bool>,
}
pub(crate) struct LocalScope {
    pub roots: Roots,
    pub replicated: bool,
    pub approved_spec: Id,
    pub validation: bool,
    /// SetupTeam accepts a previous recommendation. Selecting an individual
    /// model manually is a separate action with its own license and quota.
    pub recommended: bool,
}

impl Runtime {
    pub(crate) fn bundled_vm(&self, limits: &kithrail_isolation::Limits) -> Result<Config> {
        let mut vm = doctor::PackagePaths::current(&self.home)?.guest(limits);
        vm.image = vm
            .image
            .canonicalize()
            .context("install the Kithrail guest image first")?;
        Ok(vm)
    }
    pub(crate) fn local_backend(&self) -> &'static str {
        doctor::PackagePaths::current(&self.home).map_or("cpu", |p| p.backend())
    }
    pub(crate) fn model_storage(&self, model: &kithrail_inference::Model) -> Result<PathBuf> {
        let path = doctor::PackagePaths::current(&self.home)?.weights(model);
        if path.is_file() {
            ensure!(!path.is_symlink(), "model weights must be regular files");
            return Ok(path.canonicalize()?);
        }
        Ok(path)
    }
    /// A freshly opened control socket can receive enrollment before the
    /// sensor thread's first reading. Unknown capacity is not low capacity.
    pub(super) async fn installed_memory(&self, revision: &CancellationToken) -> Result<u64> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            ensure!(
                !revision.is_cancelled() && !self.stop.is_cancelled(),
                "setup cancelled"
            );
            let mib = self.state.lock().health.total_mib;
            if mib > 0 {
                return Ok(mib);
            }
            tokio::select! {
                _ = self.stop.cancelled() => bail!("setup cancelled"),
                _ = revision.cancelled() => bail!("setup cancelled"),
                _ = tokio::time::sleep_until(deadline) => bail!("waiting for a memory reading. Check Resources and retry when the hardware is detected"),
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        }
    }

    /// Enable only an installed worker with a signed catalog entry. No model
    /// URL, program name or image path can be chosen by the webview.
    pub(crate) async fn setup_local(
        &self,
        p: &str,
        scope: LocalScope,
        while_active: Option<bool>,
        team: Vec<LocalSetup>,
    ) -> Result<()> {
        let LocalScope {
            roots,
            replicated,
            approved_spec,
            validation,
            recommended,
        } = scope;
        ensure!(
            if team.is_empty() {
                while_active.is_none() || validation
            } else {
                while_active.is_some()
            },
            "changing the idle policy requires validation or a local model"
        );
        let mut names = BTreeSet::new();
        let local = ollama::LocalModels::read(&self.db)?;
        ensure!(
            team.len() <= local.models.len()
                && team.iter().all(
                    |m| names.insert(m.model.clone().unwrap_or_else(|| "qwen3-0.6b-q8".into()))
                ),
            "choose distinct local models"
        );
        let v = self.db.view(p)?;
        let policy = self.db.charter(p)?;
        let node = self.db.identity().id();
        let at = now();
        let grant = policy.current().execution_grant(&node, at)?;
        ensure!(
            approved_spec == digest(&v.spec),
            "project changed. Review the current input paths and checks before enrollment"
        );
        ensure!(
            !validation || policy.current().evaluator(&node, at).is_some(),
            "validation requires a trusted device and an eligible operator"
        );
        ensure!(
            team.is_empty() || v.spec.allowed_providers.contains("local"),
            "local models are not authorized in this project"
        );
        let check_recommendation = || -> Result<()> {
            if recommended {
                let current = self.access(p)?;
                ensure!(
                    current.epoch == v.epoch && digest(&current.spec) == approved_spec,
                    "Project changed during setup. Review the local team again."
                );
                let holds = self.model_holds(&current)?;
                for model in local.models.iter().filter(|m| names.contains(&m.name)) {
                    if let Some(reason) = holds.reason(&model.sha256) {
                        bail!("{} · {reason} Refresh the recommended team.", model.name);
                    }
                }
            }
            Ok(())
        };
        check_recommendation()?;
        let (mut s, revision) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        let token = self.stop.child_token();
        let exe = std::env::current_exe()?;
        let bin = exe.parent().context("missing installation directory")?;
        if s.vm.is_none() {
            let vm = self.bundled_vm(&s.guest_defaults)?;
            std::fs::create_dir_all(&vm.scratch)?;
            s.vm = Some(vm);
        }
        let vm = s.vm.as_ref().unwrap();
        let planning_only = team.iter().all(|m| {
            m.skills
                .iter()
                .all(|r| matches!(r.as_str(), "classify" | "plan" | "assist" | "discover"))
        });
        if validation || !planning_only {
            vm.require_compatible(&v.spec).context("Implementation, review and validation require a compatible environment. This computer can plan, classify and assist")?;
        }
        let compatible = vm.compatible(&v.spec) && (!replicated || v.spec.git_metadata.is_empty());
        let mut assignment = Assignment::new(v.spec.clone());
        assignment.roots = roots;
        assignment.replicated_input = replicated;
        assignment.validation = validation;
        if let Some(known) = s.projects.get(p) {
            ensure!(
                known.publication.is_none(),
                "edit publisher enrollment in node settings"
            );
            assignment.grants = known.grants.clone();
            assignment.discover = known.discover;
            if !assignment.spec.repos.is_empty()
                && !replicated
                && known.covers(&v)
                && (assignment.roots.is_empty() || assignment.roots == known.roots)
            {
                // Keep the last locally materializable base when only the roles
                // change. Input loading first tries the latest pinned revision,
                // then replays verified publication receipts over this base.
                assignment.spec = known.spec.clone();
                assignment.roots = known.roots.clone();
                assignment.replicated_input = known.replicated_input;
            }
        }
        if assignment.replicated_input {
            let snapshot = v
                .snapshot
                .as_ref()
                .context("no current snapshot has been shared")?;
            v.publication_path(&snapshot.spec)?;
            ensure!(
                v.spec.git_metadata.is_empty()
                    || (!validation
                        && team.iter().all(|m| m.skills.iter().all(|r| matches!(
                            r.as_str(),
                            "classify" | "plan" | "assist" | "discover"
                        )))),
                "this project needs locally pinned checkouts for Git provenance"
            );
        } else {
            ensure!(
                v.spec.repos.iter().all(|r| assignment
                    .roots
                    .get(&r.name)
                    .is_some_and(|root| root.is_absolute() && root.is_dir() && !root.is_symlink())),
                "missing authorized checkout"
            );
        }
        let had_discovery = assignment.discovery_granted();
        let mut selected_discovery = false;
        let mut automatic = u64::from(s.model_download_mib) * 1048576;
        let install = if team.is_empty() {
            None
        } else {
            Some(self.start_install(p, team.len(), &revision)?)
        };
        let installed_mib = if install.is_some() {
            self.installed_memory(&revision).await?
        } else {
            0
        };
        for (index, options) in team.into_iter().enumerate() {
            let progress = install.as_ref().context("missing model enrollment")?;
            ensure!(!revision.is_cancelled(), "setup cancelled");
            if index > 0 {
                check_recommendation()?;
            }
            let name = options.model.as_deref().unwrap_or("qwen3-0.6b-q8");
            let model = local
                .models
                .iter()
                .find(|m| m.name == name)
                .cloned()
                .context("This model needs a signed catalog entry or a verified local import.")?;
            s.check_model(&model, Some(&v.spec))?;
            progress.model(index + 1, &model);
            let matching = options.skills.is_empty();
            let mut roles = if matching {
                text_access(v.spec.repos.is_empty(), compatible, grant.trusted)
            } else {
                // Do not broaden a scope approved through a previous client.
                ensure!(
                    options.discover.is_none(),
                    "choose one authorization format"
                );
                options.skills
            };
            ensure!(
                matching
                    || roles.iter().all(|k| model.skills.contains(k)
                        && matches!(
                            k.as_str(),
                            "classify"
                                | "draft"
                                | "plan"
                                | "implement"
                                | "review"
                                | "assist"
                                | "discover"
                        )),
                "unsupported legacy model permission"
            );
            ensure!(
                grant.trusted || !roles.contains("review"),
                "independent review requires a trusted device"
            );
            ensure!(
                !roles.contains("draft") || v.spec.repos.is_empty(),
                "document drafting is available for document projects"
            );
            ensure!(
                !roles.contains("implement") || !v.spec.repos.is_empty(),
                "code tasks require a pinned repository"
            );
            ensure!(
                u64::from(model.ram_mib) <= installed_mib,
                "not enough memory for this model"
            );
            ensure!(
                options.gpu != Some(true) || self.local_backend() != "cpu",
                "the installed worker has no GPU backend"
            );
            let storage = self.model_storage(&model)?;
            let imported = local.imports.get(&model.name).cloned();
            ensure!(
                imported.is_none() || storage.is_file(),
                "Imported weights are missing. Re-import the verified model from its original source."
            );
            let mut downloaded = false;
            let mut worker = if let Some(w) = s.bindings.values().find_map(|b| match &b.endpoint {
                Endpoint::Local { worker } if worker.model == model.name => Some(worker.clone()),
                _ => None,
            }) {
                w
            } else {
                let weights = if storage.is_file() {
                    storage
                } else {
                    let requested = u64::from(options.quota_mib) * 1048576;
                    if requested < model.bytes {
                        ensure!(
                            s.automatic_models && automatic >= model.bytes,
                            "the local model needs an explicit download allowance"
                        );
                        automatic -= model.bytes;
                    }
                    ensure!(
                        kithrail_isolation::free_mib(&self.home)?
                            >= model.bytes.div_ceil(1048576) + u64::from(vm.limits.min_free_mib),
                        "not enough free space for this model"
                    );
                    let cache = self.home.join("models");
                    let mut reported = 0;
                    let mut last = std::time::Instant::now();
                    downloaded = true;
                    progress.received(0);
                    tokio::select! {
                        result=model.provision_with_progress(&cache,model.bytes,&token,|n|{
                            if n==model.bytes || n.saturating_sub(reported)>=model.bytes/100 || last.elapsed()>=Duration::from_secs(1){
                                reported=n;
                                last=std::time::Instant::now();
                                progress.received(n);
                            }
                        })=>result?,
                        _=revision.cancelled()=>bail!("setup cancelled"),
                    }
                };
                kithrail_inference::WorkerConfig {
                    imported,
                    executable: bin.join("kithrail-model"),
                    weights,
                    threads: std::thread::available_parallelism()
                        .map_or(2, |n| n.get().clamp(1, 4) as u16),
                    model: model.name.clone(),
                    gpu: false,
                }
            };
            if let Some(gpu) = options.gpu {
                worker.gpu = gpu;
            }
            ensure!(
                worker.executable.is_file(),
                "install the local model worker"
            );
            if !downloaded {
                progress.received(model.bytes);
                tokio::select! {
                    result=model.verify(&worker.weights)=>result?,
                    _=revision.cancelled()=>bail!("setup cancelled"),
                    _=token.cancelled()=>bail!("node stopping"),
                }
            }
            let key = s
                .bindings
                .values()
                .find(|b| b.model == model.name && matches!(b.endpoint, Endpoint::Local { .. }))
                .map(|b| b.id.clone())
                .unwrap_or_else(|| {
                    if model.name == "qwen3-0.6b-q8" {
                        "orchestrator".into()
                    } else {
                        model.name.clone()
                    }
                });
            ensure!(
                s.bindings
                    .get(&key)
                    .is_none_or(|b| matches!(b.endpoint, Endpoint::Local { .. })),
                "local worker alias is already in use"
            );
            let binding = s.bindings.entry(key.clone()).or_insert_with(|| Binding {
                id: key.clone(),
                endpoint: Endpoint::Local {
                    worker: worker.clone(),
                },
                payment: Payment::Free,
                model: model.name,
                family: model.family,
                context: model.context,
                skills: BTreeSet::new(),
                projects: Default::default(),
                disabled: false,
            });
            binding.endpoint = Endpoint::Local { worker };
            if matching
                && options.discover.unwrap_or_else(|| {
                    assignment.discover
                        && assignment.scoped(binding).skills.contains("discover")
                        && binding.projects.contains(p)
                })
            {
                roles.insert("discover".into());
            }
            for other in &binding.projects {
                // Preserve all prior project grants when adding another role.
                if let Some(a) = s.projects.get_mut(other) {
                    a.grants
                        .entry(key.clone())
                        .or_insert_with(|| binding.skills.clone());
                }
            }
            binding.skills.extend(roles.iter().cloned());
            ensure!(
                !binding.disabled,
                "enable this model in node settings before enrolling it"
            );
            binding.projects.insert(p.into());
            selected_discovery |= roles.contains("discover");
            assignment.grants.insert(key, roles);
        }
        if let Some(i) = &install {
            i.finalizing();
        }
        if selected_discovery {
            assignment.discover = true;
        }
        if had_discovery && !assignment.discovery_granted() {
            assignment.discover = false;
        }
        s.projects.insert(p.into(), assignment);
        if let Some(active) = while_active {
            if active {
                s.contribution.idle_seconds = 0;
            } else if s.contribution.idle_seconds == 0 {
                s.contribution.idle_seconds = 600;
            }
        }
        if validation || while_active.is_some() {
            s.contribution.enabled = true;
        }
        // The peer evidence may have changed while a download was running.
        check_recommendation()?;
        self.apply_settings(s, Some(&revision))
    }
}
