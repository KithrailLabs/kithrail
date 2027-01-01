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

#[cfg(test)]
mod publisher_setup;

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
    pub(super) fn discovery_granted(&self) -> bool {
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
    /// Local model and validation setup may retain an inspected enrollment.
    /// The approved base may precede signed publication receipts, but cannot
    /// be replaced with a new specification, even for the same Git remote.
    fn check_retained_publisher(&self, node: &str, v: &View, policy: &Policy) -> Result<()> {
        ensure!(
            self.covers(v),
            "Withdraw local publication before enrolling a different project specification."
        );
        policy.execution_grant(node, now())?;
        self.publisher(v)
            .context("Publisher policy changed. Withdraw local publication and inspect the current grant.")?
            .check(node, v, policy)
            .context("Check the publisher grant and project pause. Withdraw local publication before replacing an expired grant.")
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

fn runtime_identity(b: &Binding) -> impl Serialize + '_ {
    let imported = match &b.endpoint {
        Endpoint::Local { worker } => worker.imported.as_ref().map(|p| p.candidate()),
        _ => None,
    };
    (&b.generation, imported)
}

fn adapter_authority(b: &Binding) -> Id {
    digest(&(b, runtime_identity(b)))
}

impl Settings {
    /// Include node-local authorities that are intentionally omitted from
    /// settings serialization when deciding whether a running job can stay.
    pub(super) fn authority_hash(&self) -> Id {
        let identities = self
            .bindings
            .values()
            .map(runtime_identity)
            .collect::<Vec<_>>();
        digest(&(self, &self.allowed_model_licenses, identities))
    }

    /// Replay only new input enrollments onto the old snapshot. A changed
    /// checkout, project scope, shared worker or device policy must instead
    /// go through normal invalidation, even in a multi-project import.
    pub(super) fn adds_projects_only(&self, next: &Self) -> bool {
        if next.projects.len() <= self.projects.len() {
            return false;
        }
        let mut replay = self.clone();
        for (id, assignment) in &next.projects {
            if self.projects.contains_key(id) {
                continue;
            }
            if assignment.publication.is_some()
                || assignment.publication_epoch.is_some()
                || assignment.discover
                || !assignment.grants.is_empty()
                || next.bindings.values().any(|b| b.projects.contains(id))
            {
                return false;
            }
            replay.projects.insert(id.clone(), assignment.clone());
        }
        replay.authority_hash() == next.authority_hash()
    }

    /// Replay explicit new assignments to one already enrolled project. An
    /// existing binding may gain that project, never new capabilities on its
    /// previous projects. A changed shared binding still needs a fresh adapter.
    pub(super) fn added_worker_project(
        &self,
        next: &Self,
        payment: Option<&Payment>,
    ) -> Option<Id> {
        if self.projects.len() < 2 || next.projects.len() != self.projects.len() {
            return None;
        }
        let (project, assignment) = next.projects.iter().find(|(id, a)| {
            self.projects
                .get(*id)
                .is_some_and(|old| a.grants.len() > old.grants.len())
        })?;
        // An accompanying account grant must be the first one for these
        // workers. Renewal of existing assignments has its own narrower path.
        if let Some(authorization) = payment {
            let alias = authorization.account()?;
            if !matches!(authorization, Payment::Included { .. })
                || self
                    .bindings
                    .values()
                    .any(|b| b.payment.account() == Some(alias))
            {
                return None;
            }
        }
        let mut replay = self.clone();
        let prior = replay.projects.get_mut(project)?;
        for (key, access) in &assignment.grants {
            if prior.grants.contains_key(key) {
                continue;
            }
            let worker = next.bindings.get(key)?;
            if worker.disabled
                || access.is_empty()
                || !worker.projects.contains(project)
                || !access.is_subset(&worker.skills)
                || matches!(worker.payment, Payment::HardCap { .. })
                || payment.is_some_and(|p| p != &worker.payment)
            {
                return None;
            }
            if let Some(old) = replay.bindings.get_mut(key) {
                if !old.projects.insert(project.clone()) {
                    return None;
                }
            } else {
                if worker.projects.len() != 1 || worker.generation.is_some() {
                    return None;
                }
                replay.bindings.insert(key.clone(), worker.clone());
            }
            prior.grants.insert(key.clone(), access.clone());
        }
        (replay.authority_hash() == next.authority_hash()).then(|| project.clone())
    }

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
                    "provider not allowed by project. Withdraw the {} model from this project in Local access or use kithraild detach PROJECT --binding BINDING before enrolling again",
                    b.endpoint.kind()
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
    quote_for(db, b, urgent, None)
}
pub(crate) fn quote_for(
    db: &Store,
    b: &Binding,
    urgent: bool,
    work: Option<&str>,
) -> Result<(Exposure, kithrail_scheduler::Funding)> {
    quote_for_minimum(db, b, urgent, work, 1)
}
pub(crate) fn quote_for_minimum(
    db: &Store,
    b: &Binding,
    urgent: bool,
    work: Option<&str>,
    minimum: u64,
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
    ensure!(
        work.is_none_or(|key| !ledger.pending_work.contains_key(key)),
        "this account already has an unresolved request for the same work"
    );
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
    let available = ledger.available(at, urgent).units;
    ensure!(
        minimum <= 1 || available >= minimum,
        "not enough included calls to finish this review"
    );
    let mut funding = Funding::account(available, ledger.capacity, window, at, cost.micros != 0);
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
        self.commit_settings(settings, expected, account, None)
    }
    fn commit_settings(
        &self,
        settings: Settings,
        expected: Option<&CancellationToken>,
        account: Option<(providers::Authorization, kithrail_store::Allowance)>,
        retained_publisher: Option<(&str, Id)>,
    ) -> Result<()> {
        ensure!(
            !self.machine.lock().review_required(),
            "confirm this replacement computer before granting access"
        );
        let (previous, prior) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        let mut settings = settings;
        settings.attach_model_authority(&self.db, Some(&self.home))?;
        settings.validate_change(&self.db, Some(&previous))?;
        let mut registry = incarnation::Registry::load(&self.db)?;
        let prior_registry = (account.is_some()
            || settings.projects.len() > 1
            || settings.projects.len() > previous.projects.len())
        .then(|| registry.clone());
        registry.apply(self.db.identity(), &self.machine.lock(), &mut settings)?;
        let same_registry = prior_registry.as_ref() == Some(&registry);
        let added_projects =
            account.is_none() && same_registry && previous.adds_projects_only(&settings);
        let added_workers = previous
            .added_worker_project(&settings, account.as_ref().map(|(auth, _)| &auth.payment))
            .filter(|_| {
                prior_registry
                    .as_ref()
                    .is_some_and(|old| registry.preserves_agents(old))
            });
        let scoped = account.as_ref().and_then(|(auth, _)| {
            let alias = auth.payment.account()?;
            (same_registry && auth.payment_only(previous, &settings)).then(|| alias.to_owned())
        });
        let mut adapters = adapters(&self.db, &settings)?;
        let login = self.sign_in.lock();
        ensure!(
            login.as_ref().is_none_or(|pending| !settings
                .bindings
                .values()
                .any(|b| b.payment.account() == Some(pending.account.as_str()))),
            "finish changing the provider login first"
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
                login
                    .as_ref()
                    .is_none_or(|pending| pending.account != alias),
                "sign-in pending"
            );
            self.db.configure_account_and_registry(
                alias,
                ledger,
                &authorization,
                &settings,
                Some(&json!(registry)),
            )?;
        } else {
            let entries = [
                ("settings", json!(settings)),
                (incarnation::KEY, json!(registry)),
            ];
            if let Some((project, approved)) = retained_publisher {
                let prior = inner
                    .settings
                    .projects
                    .get(project)
                    .context("publisher withdrawn")?;
                let next = settings
                    .projects
                    .get(project)
                    .context("publisher missing")?;
                ensure!(
                    prior.spec == next.spec
                        && prior.roots == next.roots
                        && prior.replicated_input == next.replicated_input
                        && prior.publication == next.publication
                        && prior.publication_epoch == next.publication_epoch,
                    "Withdraw local publication before changing the publisher's inputs or grant."
                );
                // A download can race a signed policy, revision or stage change.
                // Check the projection in the same transaction as both writes,
                // even when the assignment itself was unchanged.
                let node = self.db.identity().id();
                self.db
                    .set_local_batch_if(&entries, project, |charter, view| {
                        let policy = charter.current();
                        ensure!(
                            view.publisher_state(policy) == approved,
                            "Publication changed during setup. Review the project and try again."
                        );
                        next.check_retained_publisher(&node, view, policy)
                    })?;
            } else {
                self.db.set_local_batch(&entries)?;
            }
        }
        self.db
            .set_cache_limit(u64::from(settings.max_cache_mib) * 1048576);
        self.db.set_disk_floor(settings.limits().guest.min_free_mib);
        inner.configuration.cancel();
        self.sources.clear();
        inner.configuration = CancellationToken::new();
        let preserve = added_projects || added_workers.is_some() || scoped.is_some();
        if preserve {
            // Preserve unrelated warm workers and retry history. An expired
            // or disabled binding absent from the validated set stays absent.
            for (id, adapter) in &mut adapters {
                if let Some(existing) = inner.adapters.get(id)
                    && !scoped
                        .as_deref()
                        .is_some_and(|alias| adapter.binding().payment.account() == Some(alias))
                    && adapter_authority(existing.binding()) == adapter_authority(adapter.binding())
                {
                    *adapter = existing.clone();
                } else {
                    inner.retry.remove(&format!("provider/{id}"));
                }
            }
        } else {
            inner.retry.clear();
        }
        for job in inner.jobs.values() {
            // A cancelled included call may leave a durable billing hold.
            // Only the exact retained adapter can finish an unrelated turn.
            if !preserve
                || !inner.settings.projects.contains_key(&job.project)
                || added_workers.as_ref() == Some(&job.project)
                || job.provider.as_ref().is_some_and(|provider| {
                    adapters
                        .get(&provider.binding().id)
                        .is_none_or(|p| !Arc::ptr_eq(p, provider))
                })
            {
                job.token.cancel();
            }
        }
        if inner.settings.contribution.headless != settings.contribution.headless {
            // Even toggles between polls require fresh scheduler consent.
            // Retire live pins and previews while preserving payment holds.
            inner.end_all_farming();
        }
        inner.settings = settings;
        inner.adapters = adapters;
        drop(inner);
        drop(login);
        self.publish_retirements(&registry);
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
                && let Ok(adapter) = providers::login::adapter(&self.db, b)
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
        state.end_all_farming();
        state.interrupt_setup("Stopped by device owner");
        let offer_result = state.close_offer(&self.db, "Stopped by device owner");
        let public_result = state.pause_public(&self.db);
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
        offer_result.and(public_result)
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
pub(crate) fn adapters(db: &Store, settings: &Settings) -> Result<Map<Arc<dyn Provider>>> {
    let mut result = Map::<Arc<dyn Provider>>::new();
    for (id, b) in &settings.bindings {
        if !b.disabled && b.payment.validate(b.endpoint.kind(), now()).is_ok() {
            result.insert(id.clone(), Arc::new(providers::login::adapter(db, b)?));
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
    /// Bind any desktop approval to the device policy the owner reviewed.
    /// Legacy headless callers can omit the precondition.
    pub expected_limits: Option<Id>,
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
            expected_limits,
            roots,
            replicated,
            approved_spec,
            validation,
            recommended,
        } = scope;
        // Stop local may have run while the form was open. Compare and
        // subscribe under the same lock. A later change cancels the token
        // checked by apply_settings, including during a long download.
        let (mut s, revision) = {
            let state = self.state.lock();
            ensure!(
                expected_limits.is_none_or(|hash| hash == state.settings.limits_hash()),
                "this device’s limits changed. Reopen the form to review current settings"
            );
            (state.settings.clone(), state.configuration.child_token())
        };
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
        let publisher = if let Some(known) = s.projects.get(p).filter(|a| a.publication.is_some()) {
            // An empty checkout map means "keep the enrolled checkout".
            // Any explicit map must match in full. Never switch the source
            // between a local checkout and a signed snapshot implicitly.
            ensure!(
                replicated == known.replicated_input
                    && (roots.is_empty() || (!replicated && roots == known.roots)),
                "Keep the enrolled checkouts and snapshot choice, or withdraw local publication before changing project inputs."
            );
            ensure!(
                self.db.pending(p)? == 0,
                "Wait for publisher synchronization before setup."
            );
            known.check_retained_publisher(&node, &v, policy.current())?;
            Some((p, v.publisher_state(policy.current())))
        } else {
            None
        };
        let token = self.stop.child_token();
        let exe = std::env::current_exe()?;
        let bin = exe.parent().context("missing installation directory")?;
        // Enrolling only the publisher's inputs neither authorizes a
        // merge nor runs a guest. A later worker or validation enrollment
        // still needs a local VM, even on the designated publisher.
        let publisher_inputs = team.is_empty()
            && !validation
            && v.spec.publish
            && !v.spec.repos.is_empty()
            && policy.current().publisher == node;
        if s.vm.is_none() && !publisher_inputs {
            let vm = self.bundled_vm(&s.guest_defaults)?;
            std::fs::create_dir_all(&vm.scratch)?;
            s.vm = Some(vm);
        }
        let planning_only = team.iter().all(|m| {
            m.skills
                .iter()
                .all(|r| matches!(r.as_str(), "classify" | "plan" | "assist" | "discover"))
        });
        if validation || !planning_only {
            s.vm.as_ref()
                .context("missing guest configuration")?
                .require_compatible(&v.spec).context("Implementation, review and validation require a compatible environment. This computer can plan, classify and assist")?;
        }
        let compatible = s.vm.as_ref().is_some_and(|vm| vm.compatible(&v.spec))
            && (!replicated || v.spec.git_metadata.is_empty());
        let mut assignment = Assignment::new(v.spec.clone());
        assignment.roots = roots;
        assignment.replicated_input = replicated;
        if publisher.is_some() {
            assignment = s.projects[p].clone();
        } else if let Some(known) = s.projects.get(p) {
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
        assignment.validation = validation;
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
            let vm = s.vm.as_ref().context("missing guest configuration")?;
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
            let imported = local.imports.get(&model.name).cloned();
            let existing = s.bindings.values().find_map(|b| match &b.endpoint {
                Endpoint::Local { worker } if worker.model == model.name => Some(worker.clone()),
                _ => None,
            });
            let paths = doctor::PackagePaths::current(&self.home)?;
            let preferred = existing.as_ref().map(|w| w.weights.as_path());
            if preferred.is_some_and(|p| doctor::weight_present(p, &model))
                || doctor::weight_present(&paths.weights(&model), &model)
            {
                progress.received(model.bytes);
            }
            let storage = tokio::select! {
                result=paths.verified_weights(&model, preferred)=>result?,
                _=revision.cancelled()=>bail!("setup cancelled"),
                _=token.cancelled()=>bail!("node stopping"),
            };
            let weights = match storage {
                Some(path) => path,
                None => {
                    ensure!(
                        imported.is_none(),
                        "Imported weights are missing. Re-import the verified model from its original source."
                    );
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
                }
            };
            let mut worker = if let Some(mut worker) = existing {
                worker.weights = weights;
                worker
            } else {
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
                generation: None,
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
        self.commit_settings(s, Some(&revision), None, publisher)
    }
}
