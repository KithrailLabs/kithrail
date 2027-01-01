//! Owner-only account setup. The desktop can select a model or catalog and
//! narrow project roles. A metered budget requires separate owner consent
//! through the private CLI or a native confirmation for a new account.
use super::*;
use kithrail_providers::{Binding, CLAUDE_PERSONAL, Catalog, Endpoint, Payment};
use kithrail_store::Allowance;

mod catalog;
mod cursor_access;
mod renewal;
pub use cursor_access::CursorAccess;
use renewal::Renewal;
pub(super) mod login;
pub(crate) mod usage;
use std::collections::BTreeSet;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub provider: String,
    pub account: Id,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ProviderSetup {
    pub source: Source,
    /// Exactly one of a single model or the reviewed catalog fingerprint.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub approved_catalog: Option<Id>,
    /// Retain the limits of explicit, pre-matching authorization requests.
    #[serde(default)]
    pub skills: BTreeSet<String>,
    #[serde(default)]
    pub screenshots: bool,
    #[serde(default)]
    pub included_limit: u64,
    #[serde(default)]
    pub included_hours: Option<u16>,
    #[serde(default)]
    pub approved_payment: Option<Id>,
    /// Explicit acknowledgement of the existing assignments that would
    /// regain account access. Kept separate from selecting a new model.
    #[serde(default)]
    pub approved_renewal: Option<Id>,
    /// The automatic permissions displayed before confirming. An environment
    /// or trust change must not silently widen a planning-only assignment.
    #[serde(default)]
    pub approved_access: Option<BTreeSet<String>>,
    /// Idle proposals are optional even for a fully authorized subscription.
    #[serde(default)]
    pub discover: bool,
    #[serde(default)]
    pub overages_disabled: bool,
    pub approved_spec: Id,
}
impl ProviderSetup {
    /// Desktop grants can only use included service. A metered account
    /// always needs a separate, explicit authorization from its owner.
    fn payment(
        &self,
        known: Option<Payment>,
        allowance: &Allowance,
        at: u64,
    ) -> Result<(Payment, bool)> {
        self.source.check()?;
        ensure!(
            self.approved_payment
                .as_ref()
                .is_none_or(|hash| *hash == digest(&known)),
            "account authorization changed. Check the connection again"
        );
        if let Some(payment) = &known
            && payment.validate(&self.source.provider, at).is_ok()
        {
            ensure!(
                self.included_limit == 0
                    && !self.overages_disabled
                    && self.included_hours.is_none(),
                "the account is already authorized. Review the current allowance"
            );
            return Ok((payment.clone(), false));
        }
        let hours = self.included_hours.unwrap_or(24);
        ensure!(
            (matches!(self.source.provider.as_str(), "codex" | "cursor")
                || self.source.account == CLAUDE_PERSONAL)
                && !matches!(known, Some(Payment::HardCap { .. }))
                && allowance.cap_micros == 0
                && allowance.outstanding.values().all(|cost| cost.micros == 0)
                && self.overages_disabled
                && (1..=10_000).contains(&self.included_limit)
                && (1..=168).contains(&hours),
            "confirm a bounded included allowance without overages or authorize this account separately"
        );
        Ok((
            Payment::Included {
                account: self.source.account.clone(),
                overages_disabled: true,
                expires: at
                    .checked_add(u64::from(hours) * 3600)
                    .context("invalid authorization lifetime")?,
            },
            true,
        ))
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Authorization {
    provider: String,
    pub payment: Payment,
}

/// One clock sample for both priorities. This is the remaining device budget.
/// Dispatch still checks provider quotas, pending work and statement limits.
#[derive(Default)]
pub(super) struct LocalBudget {
    pub authorized: bool,
    pub expires: Option<u64>,
    pub routine: kithrail_store::Exposure,
    pub directed: kithrail_store::Exposure,
}

impl LocalBudget {
    pub(super) fn read(
        allowance: &Allowance,
        account: &str,
        provider: &str,
        payment: &Payment,
        at: u64,
    ) -> Self {
        if payment.account() != Some(account) || payment.validate(provider, at).is_err() {
            return Self::default();
        }
        let expires = match payment {
            Payment::Included { expires, .. } | Payment::HardCap { expires, .. } => *expires,
            Payment::Free => return Self::default(),
        };
        Self {
            authorized: true,
            expires: Some(expires),
            routine: allowance.available(at, false),
            directed: allowance.available(at, true),
        }
    }
}

/// Inventory and account setup must agree on which installations count.
/// Looking up the executable never creates the private login directory.
#[cfg(windows)]
pub(super) fn codex_binary() -> Result<PathBuf> {
    bail!("Connect a private Codex installation on a Linux or macOS peer")
}
#[cfg(unix)]
pub(super) fn codex_binary() -> Result<PathBuf> {
    [
        "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
        "/Applications/Codex.app/Contents/Resources/codex",
        "/opt/homebrew/bin/codex",
        "/usr/local/bin/codex",
        "/usr/bin/codex",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
    })
    .context("install Codex CLI or ChatGPT with Codex support on this device")
}
pub(super) fn family(provider: &str, model: &str) -> String {
    let name = model.to_ascii_lowercase();
    if provider == "codex" || name.starts_with("gpt-") || name.starts_with("openai/") {
        "GPT".into()
    } else if provider == "claude" || name.starts_with("claude-") || name.starts_with("anthropic/")
    {
        "Claude".into()
    } else if name.starts_with("gemini-") {
        "Gemini".into()
    } else if name.starts_with("grok-") {
        "Grok".into()
    } else {
        "Cursor".into()
    }
}
/// No delegated use of a personal Claude Code session. Recheck at dispatch
/// because inviting another device changes authority without editing bindings.
pub(super) fn personal_allowed(endpoint: &Endpoint, policy: &Policy, node: &str) -> bool {
    !matches!(endpoint, Endpoint::ClaudeCode { .. })
        || (policy.owner == node && policy.grants.len() == 1 && policy.grants.contains_key(node))
}
impl Source {
    fn check(&self) -> Result<()> {
        ensure!(
            valid_name(&self.account)
                && matches!(self.provider.as_str(), "codex" | "claude" | "cursor"),
            "invalid provider or account alias"
        );
        ensure!(
            (self.provider == "codex") == (self.account == "codex-included"),
            "the codex-included account is dedicated to Codex on this device"
        );
        ensure!(
            self.account != CLAUDE_PERSONAL || self.provider == "claude",
            "the claude-included account is dedicated to Claude Code on this device"
        );
        Ok(())
    }
    fn key(&self) -> String {
        format!("account-authorization/{}", self.account)
    }
}
pub(super) struct PendingLogin {
    pub(super) account: Id,
    token: CancellationToken,
}
struct LoginGuard<'a>(&'a Mutex<Option<PendingLogin>>);
impl Drop for LoginGuard<'_> {
    fn drop(&mut self) {
        if let Some(pending) = self.0.lock().take() {
            pending.token.cancel();
        }
    }
}
impl Runtime {
    fn codex_endpoint(&self) -> Result<Endpoint> {
        let binary = codex_binary()?;
        let home = self.home.join("codex-login");
        #[cfg(unix)]
        if !home.try_exists()? {
            std::fs::DirBuilder::new().mode(0o700).create(&home)?;
        }
        #[cfg(unix)]
        let info = home.symlink_metadata()?;
        #[cfg(unix)]
        ensure!(
            info.is_dir() && info.mode() & 0o077 == 0 && info.uid() == unsafe { libc::geteuid() },
            "Codex login directory must be private"
        );
        Ok(Endpoint::Codex {
            executable: binary,
            home,
        })
    }
    async fn endpoint(&self, source: &Source) -> Result<Endpoint> {
        source.check()?;
        match source.provider.as_str() {
            "codex" => self.codex_endpoint(),
            "claude" if source.account == CLAUDE_PERSONAL => Ok(Endpoint::ClaudeCode {
                home: self.home.clone(),
            }),
            "claude" => Ok(Endpoint::Claude),
            "cursor" => Endpoint::cursor(&self.home.join("adapters/cursor")).await,
            _ => bail!("unknown provider"),
        }
    }
    pub(crate) async fn change_login(&self, logout: bool) -> Result<()> {
        let Endpoint::Codex { executable, home } = self.codex_endpoint()? else {
            unreachable!()
        };
        let cancel = self.stop.child_token();
        {
            let mut active = self.sign_in.lock();
            ensure!(active.is_none(), "a provider sign-in is already pending");
            let mut state = self.state.lock();
            ensure!(
                !state
                    .settings
                    .bindings
                    .values()
                    .any(|b| b.endpoint.kind() == "codex")
                    && !state
                        .jobs
                        .values()
                        .any(|j| j
                            .provider
                            .as_ref()
                            .is_some_and(|p| p.binding().endpoint.kind() == "codex")),
                "Detach Codex models from all projects on this device before changing the signed-in account"
            );
            state.configuration.cancel();
            state.configuration = CancellationToken::new();
            *active = Some(PendingLogin {
                account: "codex-included".into(),
                token: cancel.clone(),
            });
        }
        let _guard = LoginGuard(&self.sign_in);
        // A new login needs its own consent. Settled usage and unresolved holds stay put.
        self.withdraw_account("codex-included")?;
        if logout {
            kithrail_providers::codex_logout(&executable, &home).await
        } else {
            kithrail_providers::codex_login(&executable, &home, &cancel).await
        }
    }
    pub(crate) fn cancel_login(&self) {
        if let Some(active) = self.sign_in.lock().as_ref() {
            active.token.cancel();
        }
    }
    fn previous(&self, s: &Source) -> Result<Option<Payment>> {
        s.check()?;
        if let Some(b) = self
            .settings()
            .bindings
            .values()
            .find(|b| b.payment.account() == Some(&s.account))
        {
            ensure!(
                b.endpoint.kind() == s.provider,
                "this account alias already belongs to another provider"
            );
            return Ok(Some(b.payment.clone()));
        }
        if let Some(entry) = self.db.local::<Authorization>(&s.key())? {
            ensure!(
                entry.provider == s.provider,
                "this account alias already belongs to another provider"
            );
            return Ok(Some(entry.payment));
        }
        Ok(None)
    }

    pub(crate) fn authorize(
        &self,
        s: Source,
        payment: Payment,
        allowance: Allowance,
        unused_only: bool,
    ) -> Result<()> {
        s.check()?;
        self.check_sign_in(&s)?;
        ensure!(
            payment.account() == Some(&s.account),
            "mismatched provider account"
        );
        let at = now();
        payment.validate(&s.provider, at)?;
        ensure!(
            allowance.capacity > 0 && allowance.in_window(at),
            "provide an active allowance"
        );
        match payment {
            Payment::HardCap {
                ceiling_micros,
                calls_per_statement,
                ..
            } => {
                ensure!(
                    allowance.cap_micros >= ceiling_micros,
                    "provider ceiling exceeds the owner's spending limit"
                );
                ensure!(
                    u64::from(calls_per_statement) <= allowance.capacity,
                    "calls per statement exceed the account call limit"
                );
            }
            Payment::Included { .. } => ensure!(
                allowance.cap_micros == 0,
                "included tasks may not carry a monetary budget"
            ),
            Payment::Free => bail!("remote accounts cannot be free"),
        }
        let (mut config, rev) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        let previous = self.previous(&s)?;
        if unused_only {
            // The desktop confirmation is only for a new account. It must
            // never revive an existing assignment, even after withdrawal.
            ensure!(
                previous.is_none()
                    && self.db.allowance(&s.account)? == Allowance::default()
                    && self.db.billing_history(&s.account, None)?.is_empty(),
                "this account already has a history. Use the owner CLI to review the existing allowance"
            );
        }
        if matches!(payment, Payment::HardCap { .. }) {
            renewal::check_metered_transition(&config, &s.account)?;
        }
        for binding in config
            .bindings
            .values_mut()
            .filter(|b| b.payment.account() == Some(&s.account))
        {
            ensure!(
                binding.endpoint.kind() == s.provider,
                "account alias collision"
            );
            binding.payment = payment.clone();
        }
        let authorization = Authorization {
            provider: s.provider,
            payment,
        };
        self.apply_account(config, Some(&rev), Some((authorization, allowance)))
    }

    async fn checked_catalog(
        &self,
        endpoint: &Endpoint,
        source: &Source,
        guard: &kithrail_providers::LoginCheck,
        rev: &CancellationToken,
    ) -> Result<(Catalog, Vec<kithrail_providers::RateSignal>)> {
        let signals = Arc::new(Mutex::new(Vec::new()));
        let capture = signals.clone();
        let started = now();
        let result = tokio::select! {
            _=rev.cancelled()=>bail!("provider settings changed during discovery"),
            result=endpoint.discover_observed(&source.account,Some(guard),Some(Arc::new(move|event|{
                if let Update::ClaudeWindow{signal}=event {
                    capture.lock().push(signal);
                }
            })))=>result,
        };
        let mut observations = std::mem::take(&mut *signals.lock());
        if !observations.is_empty() {
            ensure!(
                source.account == CLAUDE_PERSONAL
                    && matches!(endpoint, Endpoint::ClaudeCode { .. }),
                "invalid catalog response"
            );
            let _state = self.state.lock();
            ensure!(!rev.is_cancelled(), "refresh the provider list");
            if self
                .db
                .local::<Id>(&format!("provider-login/{CLAUDE_PERSONAL}"))?
                .is_some()
            {
                self.observe_claude_catalog(&observations, started, result.is_ok())?;
                observations.clear();
            }
        }
        Ok((result?, observations))
    }

    pub(crate) async fn provider_models(&self, s: &Source) -> Result<Value> {
        let endpoint = self.endpoint(s).await?;
        let subscriber = Arc::new(Mutex::new(None));
        let inspection = if s.provider == "cursor" {
            login::Use::Setup(subscriber.clone())
        } else {
            login::Use::Inspect
        };
        let guard = login::guard(&self.db, &s.provider, &s.account, inspection);
        let rev = self.state.lock().configuration.child_token();
        self.check_sign_in(s)?;
        let terms = self.previous(s)?;
        let (mut catalog, _) = self.checked_catalog(&endpoint, s, &guard, &rev).await?;
        // A slow response must not restore a session's private readings after
        // the owner changed logins, updated settings or withdrew the grant.
        let state = self.state.lock();
        ensure!(!rev.is_cancelled(), "refresh the provider list");
        let allowance = self.db.allowance(&s.account)?;
        if let Some(meta) = &mut catalog.cursor {
            meta.binding = subscriber.lock().clone();
        }
        let offer = catalog::Offer::new(&state.settings, s, &catalog, terms.as_ref())?;
        let renewal = Renewal::preview(&state.settings, &s.account);
        let introductions = offer.introductions(&self.db, s)?;
        if let Some(status) = &catalog.limits {
            self.observe_limits(&s.account, status)?;
        }
        let budget = terms.as_ref().map_or_else(LocalBudget::default, |payment| {
            LocalBudget::read(&allowance, &s.account, &s.provider, payment, now())
        });
        Ok(
            json!({"catalog":catalog,"offer":offer,"introductions":introductions.pending,
            "requires_enrollment":introductions.reenroll,"authorized":budget.authorized,
            "payment":terms,"payment_revision":digest(&terms),"renewal":renewal,"allowance":allowance,"routine_calls":budget.routine.units}),
        )
    }
    pub(crate) async fn setup_provider(&self, project: &str, opts: ProviderSetup) -> Result<()> {
        let source = &opts.source;
        let endpoint = self.endpoint(source).await?;
        let view = self.db.view(project)?;
        let grant = self.db.charter(project)?;
        ensure!(
            personal_allowed(&endpoint, grant.current(), &self.db.identity().id()),
            "Claude Code subscriptions can only work on this owner's personal projects"
        );
        let owner = grant
            .current()
            .execution_grant(&self.db.identity().id(), now())?;
        ensure!(
            view.spec.allowed_providers.contains(&source.provider)
                && digest(&view.spec) == opts.approved_spec,
            "approve this provider in the current project specification first"
        );
        let (mut config, rev) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        self.check_sign_in(source)?;
        let subscriber = Arc::new(Mutex::new(None));
        let guard = login::guard(
            &self.db,
            &source.provider,
            &source.account,
            login::Use::Setup(subscriber.clone()),
        );
        let (mut catalog, observations) = self
            .checked_catalog(&endpoint, source, &guard, &rev)
            .await?;
        let known = self.previous(source)?;
        let (payment, renewing) =
            opts.payment(known, &self.db.allowance(&source.account)?, now())?;
        if let Some(meta) = &mut catalog.cursor {
            meta.binding = subscriber.lock().clone();
            cursor_access::allow(meta, &payment)?;
            ensure!(
                !matches!(payment, Payment::Included { .. }) || opts.approved_catalog.is_some(),
                "review the current Cursor owner and catalog before authorizing included calls"
            );
        }
        if renewing {
            opts.renew_included(&mut config, &payment)?;
        } else {
            ensure!(
                opts.approved_renewal.is_none(),
                "review the active allowance again"
            );
        }
        if let Some(status) = &catalog.limits {
            let _state = self.state.lock();
            ensure!(
                !rev.is_cancelled(),
                "provider settings changed during setup"
            );
            self.observe_limits(&source.account, status)?;
        }
        if config.vm.is_none() {
            let vm = self.bundled_vm(&config.guest_defaults)?;
            std::fs::create_dir_all(&vm.scratch)?;
            config.vm = Some(vm);
        }
        let unassigned = !config.projects.contains_key(project);
        if unassigned && view.spec.repos.is_empty() {
            config
                .projects
                .insert(project.into(), Assignment::new(view.spec.clone()));
        }
        Self::grant_selection(
            &mut config,
            &view,
            owner.trusted,
            endpoint,
            &catalog,
            payment.clone(),
            &opts,
        )?;
        ensure!(
            !rev.is_cancelled() && digest(&self.db.view(project)?.spec) == opts.approved_spec,
            "project or local permissions changed"
        );
        let update = if renewing {
            let allowance = Allowance {
                capacity: opts.included_limit,
                start: now(),
                reset: Some(match payment {
                    Payment::Included { expires, .. } => expires,
                    _ => unreachable!(),
                }),
                ..Default::default()
            };
            Some((
                Authorization {
                    provider: source.provider.clone(),
                    payment,
                },
                allowance,
            ))
        } else {
            None
        };
        if let Some(tag) = subscriber.lock().as_ref() {
            let _state = self.state.lock();
            ensure!(!rev.is_cancelled(), "provider changed during setup");
            self.db.check_subscriber(
                &source.account,
                &source.provider,
                tag,
                kithrail_store::SubscriberCheck::Enroll,
            )?;
            // This first successful setup just bound the login. Prior
            // previews for an unenrolled account never leave readings.
            self.observe_claude_catalog(&observations, 0, true)?;
        }
        self.apply_account(config, Some(&rev), update)
    }
    fn grant_provider(
        config: &mut Settings,
        v: &View,
        trusted: bool,
        endpoint: Endpoint,
        catalog: &Catalog,
        payment: Payment,
        opts: &ProviderSetup,
    ) -> Result<()> {
        let p = &v.project;
        let source = &opts.source;
        source.check()?;
        payment.validate(&source.provider, now())?;
        ensure!(
            matches!(endpoint, Endpoint::ClaudeCode { .. }) == (source.account == CLAUDE_PERSONAL),
            "choose the matching Claude connection"
        );
        ensure!(
            catalog.provider == source.provider
                && endpoint.kind() == source.provider
                && payment.account() == Some(&source.account)
                && v.spec.allowed_providers.contains(&source.provider),
            "provider mismatch"
        );
        let model = catalog
            .models
            .iter()
            .find(|m| m.id == opts.model)
            .context("requested model is not in the provider catalog")?;
        ensure!(
            source.provider != "cursor"
                || !matches!(payment, Payment::Included { .. })
                || kithrail_providers::cursor_first_party(&model.id),
            "this Cursor model is outside the included first-party list"
        );
        ensure!(
            source.provider != "codex" || catalog.limits.as_ref().is_some_and(|s| s.included),
            "Codex included usage is currently unavailable"
        );
        let a = config
            .projects
            .get(p)
            .context("enroll local checkouts or an approved snapshot first")?;
        ensure!(
            a.covers(v),
            "review changed project access before assigning a model"
        );
        let compatible = config.vm.as_ref().is_some_and(|vm| vm.compatible(&v.spec))
            && (!a.replicated_input || v.spec.git_metadata.is_empty());
        let mut access = if opts.skills.is_empty() {
            // Cloud text generation handles both prose and code through the
            // same bounded proposal path. No automatic screenshot access.
            settings::text_access(false, compatible, trusted)
        } else {
            ensure!(!opts.screenshots, "choose one authorization format");
            opts.skills.clone()
        };
        ensure!(
            opts.approved_access
                .as_ref()
                .is_none_or(|seen| { opts.skills.is_empty() && *seen == access }),
            "guest compatibility or review access changed. Review the model assignment again"
        );
        if opts.screenshots {
            access.insert("visual".into());
        }
        ensure!(
            access.iter().all(|s| matches!(
                s.as_str(),
                "classify" | "plan" | "implement" | "review" | "visual" | "assist"
            )),
            "unsupported model permission"
        );
        if opts.discover {
            ensure!(
                opts.skills.is_empty()
                    && matches!(
                        payment,
                        Payment::Included {
                            overages_disabled: true,
                            ..
                        }
                    ),
                "idle proposals need a separate included usage grant with automatic matching"
            );
            access.insert("discover".into());
        }
        ensure!(
            !access.contains("review") || trusted,
            "independent review requires a trusted peer"
        );
        ensure!(
            !access.contains("visual")
                || (model.images && source.provider != "cursor" && access.contains("review")),
            "model cannot perform visual review"
        );
        if access.contains("implement") || access.contains("review") {
            ensure!(compatible, "project environment unavailable");
        }
        let key = config
            .bindings
            .values()
            .find(|b| b.model == opts.model && b.endpoint.kind() == source.provider)
            .map(|b| b.id.clone())
            .unwrap_or_else(|| format!("{}-{}", source.provider, &digest(&opts.model)[..16]));
        let record = config
            .bindings
            .entry(key.clone())
            .or_insert_with(|| Binding {
                generation: None,
                id: key.clone(),
                model: model.id.clone(),
                family: family(&source.provider, &model.id),
                context: model.context,
                endpoint: endpoint.clone(),
                skills: BTreeSet::new(),
                projects: BTreeSet::new(),
                payment: payment.clone(),
                disabled: false,
            });
        ensure!(
            !record.disabled
                && record.endpoint.kind() == source.provider
                && record.model == opts.model
                && record.payment == payment,
            "existing model uses different credentials or is disabled"
        );
        // An earlier installation can have persisted an unusable Node path.
        // The approved model uses the same provider account and newly probed
        // runtime. Other models keep their own assignments.
        if matches!(endpoint, Endpoint::Cursor { .. }) {
            record.endpoint = endpoint;
        }
        record.context = record.context.min(model.context);
        for other in &record.projects {
            if let Some(a) = config.projects.get_mut(other) {
                a.grants
                    .entry(key.clone())
                    .or_insert_with(|| record.skills.clone());
            }
        }
        record.skills.extend(access.iter().cloned());
        record.projects.insert(p.clone());
        let assignment = config.projects.get_mut(p).unwrap();
        let had_discovery = assignment.discovery_granted();
        assignment.grants.insert(key, access);
        if opts.discover {
            assignment.discover = true;
        } else if had_discovery && !assignment.discovery_granted() {
            assignment.discover = false;
        }
        Ok(())
    }
}

impl Runtime {
    pub(crate) fn account_status(&self, account: &str) -> Result<Value> {
        ensure!(valid_name(account), "invalid account alias");
        let state = self.state.lock();
        let authorization = self
            .db
            .local::<Authorization>(&format!("account-authorization/{account}"))?;
        let allowance = self.db.allowance(account)?;
        let usage = self.db.account_usage(account)?;
        let summary = self.account_summary(account, &allowance, usage.tokens)?;
        let active: Vec<_> = allowance
            .outstanding
            .keys()
            .filter(|id| state.inflight.contains_key(*id))
            .collect();
        let models:Vec<_>=state.settings.bindings.values().filter(|b|b.payment.account()==Some(account))
            .map(|b|json!({"id":b.id,"provider":b.endpoint.kind(),"model":b.model,"payment":b.payment})).collect();
        let budget = authorization
            .as_ref()
            .map_or_else(LocalBudget::default, |grant| {
                LocalBudget::read(&allowance, account, &grant.provider, &grant.payment, now())
            });
        Ok(
            json!({"account":account,"authorization":authorization,"models":models,
            "renewal":Renewal::preview(&state.settings,account),
            "remaining":budget.routine,"urgent":budget.directed,
            "allowance":allowance,"in_flight":active,"usage":summary,"model_usage":usage.models}),
        )
    }
    pub(crate) fn settle_account(
        &self,
        account: &str,
        reservation: &str,
        actual: &kithrail_store::Exposure,
    ) -> Result<()> {
        let state = self.state.lock();
        ensure!(
            !state.inflight.contains_key(reservation),
            "cannot settle an active invocation"
        );
        self.db.settle(account, reservation, actual)?;
        drop(state);
        self.bump("");
        Ok(())
    }
    pub(crate) fn withdraw_account(&self, account: &str) -> Result<()> {
        ensure!(valid_name(account), "invalid account alias");
        let mut state = self.state.lock();
        let mut config = state.settings.clone();
        let mut removed = BTreeSet::new();
        let mut affected = vec![];
        let node = self.db.identity().id();
        config.bindings.retain(|key, b| {
            if b.payment.account() != Some(account) {
                return true;
            }
            removed.insert(key.clone());
            for project in &b.projects {
                affected.push((project.clone(), workflow::identity(&node, b)));
            }
            false
        });
        for assignment in config.projects.values_mut() {
            let had_discovery = assignment.discovery_granted();
            assignment.grants.retain(|id, _| !removed.contains(id));
            if had_discovery && !assignment.discovery_granted() {
                assignment.discover = false;
            }
        }
        let mut registry = incarnation::Registry::load(&self.db)?;
        registry.revoke_account(self.db.identity(), account);
        self.db
            .withdraw_account_and_registry(account, &config, Some(&json!(registry)))?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        for job in state.jobs.values() {
            if job.binding_id().is_some_and(|id| removed.contains(id)) {
                job.token.cancel()
            }
        }
        for id in removed {
            state.adapters.remove(&id);
            state.available.remove(&id);
        }
        state.settings = config;
        drop(state);
        self.publish_retirements(&registry);
        for (project, id) in affected {
            if registry.retired(&id) {
                continue;
            }
            if let Ok(view) = self.db.view(&project)
                && let Some(mut agent) = view.agents.get(&id).cloned()
            {
                agent.capabilities.clear();
                let _ = self.event(&project, Action::Profile { agent });
            }
        }
        self.bump("");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;
    use kithrail_providers::{AvailableModel, CodexStatus};

    #[test]
    fn local_budget_requires_both_a_current_grant_and_a_device_window() {
        let ledger = Allowance {
            capacity: 100,
            start: 100,
            reset: Some(300),
            cap_micros: 500,
            ..Allowance::default()
        };
        let grant = Payment::HardCap {
            account: "hosted".into(),
            expires: 200,
            non_reloading: true,
            ceiling_micros: 500,
            calls_per_statement: 1,
        };
        let current = |at| LocalBudget::read(&ledger, "hosted", "claude", &grant, at);
        let closed = |budget: LocalBudget| {
            assert_eq!(budget.routine, kithrail_store::Exposure::default());
            assert_eq!(budget.directed, kithrail_store::Exposure::default());
        };
        closed(current(99));
        let open = current(100);
        assert!(open.authorized);
        assert_eq!(open.expires, Some(200));
        assert_eq!((open.routine.units, open.directed.units), (80, 95));
        assert_eq!(current(199).directed.micros, 500);
        assert!(!current(200).authorized);
        closed(current(200));
        closed(LocalBudget::read(&ledger, "other", "claude", &grant, 150));
        closed(LocalBudget::read(&ledger, "hosted", "codex", &grant, 150));
        let included = Payment::Included {
            account: "separate".into(),
            expires: 400,
            overages_disabled: true,
        };
        let other = Allowance {
            cap_micros: 0,
            ..ledger
        };
        let read = |at| LocalBudget::read(&other, "separate", "codex", &included, at);
        assert_eq!(read(200).routine.units, 80);
        assert!(read(300).authorized);
        closed(read(300));
    }

    fn capabilities() -> Catalog {
        Catalog {
            provider: "codex".into(),
            cursor: None,
            models: vec![AvailableModel {
                id: "model-v1".into(),
                images: false,
                context: 16384,
            }],
            limits: Some(CodexStatus {
                included: true,
                authenticated: true,
                ..Default::default()
            }),
        }
    }
    fn source() -> Source {
        Source {
            provider: "codex".into(),
            account: "codex-included".into(),
        }
    }
    fn payment() -> Payment {
        Payment::Included {
            account: "codex-included".into(),
            overages_disabled: true,
            expires: now() + 3600,
        }
    }
    fn endpoint() -> Endpoint {
        Endpoint::Codex {
            executable: "/usr/bin/example".into(),
            home: "/sample".into(),
        }
    }
    #[test]
    fn an_included_grant_needs_owner_consent_and_cannot_replace_a_metered_account() -> Result<()> {
        let mut form: ProviderSetup = serde_json::from_value(json!({
            "source":{"provider":"cursor","account":"owner"},"model":"sample",
            "skills":["plan"],"approved_spec":"sample","included_limit":5
        }))?;
        let empty = Allowance::default();
        assert!(form.payment(None, &empty, 100).is_err());
        form.overages_disabled = true;
        let (day, new) = form.payment(None, &empty, 100)?;
        assert!(new && matches!(day, Payment::Included { expires: 86500, .. }));
        form.included_hours = Some(168);
        let (week, _) = form.payment(None, &empty, 100)?;
        assert!(matches!(
            week,
            Payment::Included {
                expires: 604900,
                ..
            }
        ));
        assert!(form.payment(Some(week.clone()), &empty, 200).is_err());
        let metered = Payment::HardCap {
            account: "owner".into(),
            non_reloading: true,
            ceiling_micros: 500,
            calls_per_statement: 1,
            expires: 70,
        };
        assert!(form.payment(Some(metered), &empty, 100).is_err());
        let previous = Allowance {
            cap_micros: 500,
            ..Default::default()
        };
        assert!(form.payment(None, &previous, 100).is_err());
        for hours in [0, 169] {
            form.included_hours = Some(hours);
            assert!(form.payment(None, &empty, 100).is_err());
        }
        form.included_hours = None;
        form.source.provider = "claude".into();
        assert!(form.payment(None, &empty, 100).is_err());
        form.source.provider = "cursor".into();
        form.overages_disabled = false;
        form.included_limit = 0;
        form.approved_payment = Some(digest(&Some(day)));
        assert!(form.payment(Some(week.clone()), &empty, 200).is_err());
        form.approved_payment = Some(digest(&Some(&week)));
        assert_eq!(
            form.payment(Some(week.clone()), &empty, 200)?,
            (week, false)
        );
        Ok(())
    }

    #[test]
    fn the_included_login_alias_cannot_be_reused_for_another_provider() -> Result<()> {
        let mut other = source();
        other.check()?;
        other.provider = "cursor".into();
        assert!(other.check().is_err());
        other.account = "cursor-team".into();
        other.check()?;
        other.provider = "codex".into();
        assert!(other.check().is_err());
        other.account = CLAUDE_PERSONAL.into();
        assert!(other.check().is_err());
        other.provider = "cursor".into();
        assert!(other.check().is_err());
        other.provider = "claude".into();
        other.check()?;
        Ok(())
    }

    #[tokio::test]
    async fn personal_claude_stays_on_the_owner_and_separate_from_metered_calls() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Store::open(home.path().join("state.db"), Identity::generate())?;
        let project = db.create(ProjectSpec::observe("Receiver", "Work together"))?;
        let node = db.identity().id();
        let rt = Runtime::new(db.clone(), home.path().into(), None)?;
        let personal = Source {
            provider: "claude".into(),
            account: CLAUDE_PERSONAL.into(),
        };
        let endpoint = rt.endpoint(&personal).await?;
        assert!(matches!(&endpoint,Endpoint::ClaudeCode{home:private} if private==home.path()));
        let mut rule = db.charter(&project)?.current().clone();
        assert!(personal_allowed(&endpoint, &rule, &node));
        assert!(!personal_allowed(&endpoint, &rule, "other"));
        rule.grants
            .insert("other".into(), rule.grants[&node].clone());
        assert!(!personal_allowed(&endpoint, &rule, &node));
        assert!(personal_allowed(&Endpoint::Claude, &rule, &node));

        let mut form: ProviderSetup = serde_json::from_value(json!({
            "source":{"provider":"claude","account":CLAUDE_PERSONAL},"skills":["plan"],
            "approved_spec":"x","included_limit":10,"included_hours":1,"overages_disabled":true
        }))?;
        let (payment, fresh) = form.payment(None, &Allowance::default(), now())?;
        assert!(fresh && matches!(payment, Payment::Included { .. }));
        let mut binding = Binding {
            generation: None,
            id: "worker".into(),
            endpoint,
            payment,
            model: "claude-sonnet-5-5".into(),
            family: "Claude".into(),
            context: 32768,
            skills: form.skills.clone(),
            projects: [project].into(),
            disabled: false,
        };
        binding.check()?;
        binding.skills.insert("visual".into());
        assert!(binding.check().is_err());
        binding.skills.remove("visual");
        binding.endpoint = Endpoint::Claude;
        assert!(binding.check().is_err());
        form.source.account = "other".into();
        assert!(form.payment(None, &Allowance::default(), now()).is_err());
        form.source = personal;
        form.overages_disabled = false;
        assert!(form.payment(None, &Allowance::default(), now()).is_err());
        let metered = Payment::HardCap {
            account: CLAUDE_PERSONAL.into(),
            ceiling_micros: 10,
            non_reloading: true,
            calls_per_statement: 1,
            expires: now() + 3600,
        };
        assert!(metered.validate("claude", now()).is_err());
        assert!(db.billing_history(CLAUDE_PERSONAL, None)?.is_empty());
        Ok(())
    }
    #[test]
    fn reassigning_cursor_repairs_the_runtime_without_moving_accounts() -> Result<()> {
        let mut spec = ProjectSpec::observe("Repair", "Check the current runtime");
        spec.allowed_providers.insert("cursor".into());
        let view = View {
            project: "sample".into(),
            spec,
            ..Default::default()
        };
        let mut settings = Settings::default();
        settings
            .projects
            .insert(view.project.clone(), Assignment::new(view.spec.clone()));
        let mut catalog = capabilities();
        catalog.provider = "cursor".into();
        catalog.models[0].id = "composer-2.5".into();
        catalog.limits = None;
        let expires = now() + 3600;
        let apply = |settings: &mut Settings, path: &str, account: &str| {
            let options = ProviderSetup {
                source: Source {
                    provider: "cursor".into(),
                    account: account.into(),
                },
                model: catalog.models[0].id.clone(),
                approved_catalog: None,
                screenshots: false,
                skills: ["assist".into()].into(),
                included_limit: 0,
                included_hours: None,
                approved_payment: None,
                approved_renewal: None,
                approved_access: None,
                discover: false,
                overages_disabled: false,
                approved_spec: digest(&view.spec),
            };
            Runtime::grant_provider(
                settings,
                &view,
                false,
                Endpoint::Cursor {
                    node: path.into(),
                    adapter: "/fixture".into(),
                },
                &catalog,
                Payment::Included {
                    account: account.into(),
                    overages_disabled: true,
                    expires,
                },
                &options,
            )
        };
        apply(&mut settings, "/old", "original")?;
        let before = settings.bindings.first_key_value().unwrap().0.clone();
        assert!(apply(&mut settings, "/unapproved", "other").is_err());
        assert!(
            matches!(&settings.bindings[&before].endpoint,Endpoint::Cursor{node,..} if node==std::path::Path::new("/old"))
        );
        apply(&mut settings, "/new", "original")?;
        assert_eq!(settings.bindings.len(), 1);
        let binding = &settings.bindings[&before];
        assert!(
            matches!(&binding.endpoint,Endpoint::Cursor{node,..} if node==std::path::Path::new("/new"))
        );
        assert_eq!(binding.payment.account(), Some("original"));
        Ok(())
    }

    #[test]
    fn roles_are_limited_to_the_grant_and_model_capabilities() -> Result<()> {
        let mut v = View {
            project: "sample".into(),
            spec: ProjectSpec::observe("Pilot", "Check account boundaries"),
            ..Default::default()
        };
        let mut config = Settings::default();
        let mut options = ProviderSetup {
            source: source(),
            model: "model-v1".into(),
            approved_catalog: None,
            screenshots: false,
            skills: ["assist".to_owned()].into(),
            included_limit: 0,
            included_hours: None,
            approved_payment: None,
            approved_renewal: None,
            approved_access: None,
            discover: false,
            overages_disabled: false,
            approved_spec: digest(&v.spec),
        };
        let apply = |s: &mut Settings, v: &View, opts: &ProviderSetup, models: &Catalog| {
            Runtime::grant_provider(s, v, false, endpoint(), models, payment(), opts)
        };
        assert!(apply(&mut config, &v, &options, &capabilities()).is_err());
        v.spec.allowed_providers.insert("codex".into());
        config
            .projects
            .insert(v.project.clone(), Assignment::new(v.spec.clone()));
        let mut absent = capabilities();
        absent.limits.as_mut().unwrap().included = false;
        assert!(apply(&mut config, &v, &options, &absent).is_err());
        options.skills = ["review".into()].into();
        assert!(apply(&mut config, &v, &options, &capabilities()).is_err());
        options.skills = ["review".into(), "visual".into()].into();
        assert!(
            Runtime::grant_provider(
                &mut config,
                &v,
                true,
                endpoint(),
                &capabilities(),
                payment(),
                &options
            )
            .is_err()
        );
        assert!(config.bindings.is_empty());
        options.skills = ["plan".into()].into();
        apply(&mut config, &v, &options, &capabilities())?;
        v.project = "other".into();
        config
            .projects
            .insert(v.project.clone(), Assignment::new(v.spec.clone()));
        options.skills = ["assist".into()].into();
        apply(&mut config, &v, &options, &capabilities())?;
        assert_eq!(config.bindings.len(), 1);
        let b = config.bindings.values().next().unwrap();
        assert_eq!(
            config.projects["sample"].scoped(b).skills,
            ["plan".into()].into()
        );
        assert_eq!(
            config.projects["other"].scoped(b).skills,
            ["assist".into()].into()
        );
        assert!(!config.contribution.enabled);
        Ok(())
    }
    #[tokio::test]
    async fn setup_denies_unbounded_and_project_inconsistent_routes() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Store::open(home.path().join("state.db"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), home.path().into(), None)?;
        let project = db.create(ProjectSpec::observe("Account", "Private contributions"))?;
        let source = Source {
            provider: "claude".into(),
            account: "studio".into(),
        };
        let settings = ProviderSetup {
            screenshots: false,
            source: source.clone(),
            approved_catalog: None,
            model: "test".into(),
            skills: ["assist".into()].into(),
            included_limit: 0,
            included_hours: None,
            approved_payment: None,
            approved_renewal: None,
            approved_access: None,
            discover: false,
            overages_disabled: false,
            approved_spec: digest(&db.view(&project)?.spec),
        };
        let result = rt.setup_provider(&project, settings).await;
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("project specification")
        );
        let budget = Allowance {
            capacity: 20,
            cap_micros: 100,
            ..Default::default()
        };
        let metered = |hard, cap| Payment::HardCap {
            account: "studio".into(),
            non_reloading: hard,
            calls_per_statement: 1,
            ceiling_micros: cap,
            expires: now() + 3600,
        };
        assert!(
            rt.authorize(source.clone(), metered(false, 100), budget.clone(), false)
                .is_err()
        );
        assert!(
            rt.authorize(source.clone(), metered(true, 101), budget.clone(), false)
                .is_err()
        );
        assert!(
            rt.authorize(source.clone(), payment(), budget.clone(), false)
                .is_err()
        );
        assert_eq!(db.allowance("studio")?, Allowance::default());
        rt.authorize(source.clone(), metered(true, 100), budget.clone(), true)?;
        assert!(
            rt.authorize(source.clone(), metered(true, 90), budget.clone(), true)
                .is_err()
        );
        assert_eq!(db.allowance("studio")?.cap_micros, 100);
        assert!(rt.previous(&source)?.is_some());
        rt.withdraw_account("studio")?;
        assert!(
            rt.authorize(source.clone(), metered(true, 100), budget.clone(), true)
                .is_err()
        );
        rt.authorize(source, metered(true, 100), budget, false)?;
        assert!(rt.settings().bindings.is_empty());
        assert!(!rt.settings().contribution.enabled);
        Ok(())
    }
}
