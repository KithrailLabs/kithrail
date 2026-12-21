//! Account-scoped quota snapshots are private hints. A fresh denial blocks
//! sibling agents. A snapshot never authorizes a turn or releases a hold.
use super::*;
use kithrail_providers::{CodexStatus, WindowPolicy};
use kithrail_store::TokenTotals;

const FRESH_SECONDS: u64 = 300;
const CODEX: &str = "codex-included";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Reading {
    pub at: u64,
    pub status: CodexStatus,
}

impl Reading {
    fn fresh(&self, at: u64) -> bool {
        at.checked_sub(self.at)
            .is_some_and(|age| age < FRESH_SECONDS)
            && [self.status.resets_at, self.status.secondary_resets_at]
                .into_iter()
                .flatten()
                .all(|reset| reset > at)
    }

    fn allows(&self, allowance: &Allowance, urgent: bool, at: u64) -> bool {
        self.status.allows(
            WindowPolicy {
                reserve: allowance.reserve_percent,
                emergency: allowance.emergency_percent,
                urgent,
            },
            at,
        )
    }
}

#[derive(Serialize)]
pub(crate) struct AccountSummary {
    tokens: TokenTotals,
    subscription: Option<Reading>,
    fresh: bool,
    routine: bool,
    directed: bool,
}

fn reading(db: &Store, account: &str) -> Result<Option<Reading>> {
    db.local(&format!("limits/account/{account}"))
}

/// Return the highest current quota pressure in basis points. Local budgets
/// can be more restrictive. Usage percentages are never added together.
pub(crate) fn window_pressure(
    db: &Store,
    b: &Binding,
    allowance: &Allowance,
    urgent: bool,
    at: u64,
) -> Result<u16> {
    if matches!(b.endpoint, Endpoint::Codex { .. })
        && let Some(account) = b.payment.account()
        && let Some(sample) = reading(db, account)?
        && sample.fresh(at)
    {
        ensure!(
            sample.allows(allowance, urgent, at),
            "included account unavailable or reserved"
        );
        let s = &sample.status;
        let mut pressure = 0;
        for (used, reset, minutes) in [
            (s.primary, s.resets_at, s.primary_minutes),
            (s.secondary, s.secondary_resets_at, s.secondary_minutes),
        ] {
            if let Some(used) = used {
                let window = reset.zip(minutes).and_then(|(end, mins)| {
                    let start = end.checked_sub(mins.checked_mul(60)?)?;
                    Some((start, end))
                });
                let portion = kithrail_scheduler::Funding::account(
                    100_u64.saturating_sub(used),
                    100,
                    window,
                    at,
                    false,
                );
                pressure = pressure.max(portion.scarcity);
            }
        }
        return Ok(pressure);
    }
    Ok(0)
}

struct PendingCheck {
    configuration: CancellationToken,
    last_reading: Option<u64>,
}

impl Runtime {
    pub(crate) fn observe_limits(&self, account: &str, status: &CodexStatus) -> Result<()> {
        ensure!(valid_name(account), "invalid account alias");
        self.db.set_local(
            &format!("limits/account/{account}"),
            &Reading {
                at: now(),
                status: status.clone(),
            },
        )?;
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    pub(crate) fn account_summary(
        &self,
        account: &str,
        a: &Allowance,
        tokens: TokenTotals,
    ) -> Result<AccountSummary> {
        let at = now();
        let subscription = reading(&self.db, account)?;
        let permits = |urgent| {
            subscription
                .as_ref()
                .is_some_and(|s| s.fresh(at) && s.allows(a, urgent, at))
        };
        Ok(AccountSummary {
            tokens,
            fresh: subscription.as_ref().is_some_and(|s| s.fresh(at)),
            routine: permits(false),
            directed: permits(true),
            subscription,
        })
    }

    // One read per active account, independent of model and project count.
    fn subscription_due(&self, at: u64) -> Result<Option<PendingCheck>> {
        let (configuration, active) = {
            let inner = self.state.lock();
            if inner
                .settings
                .contribution
                .blocked(&inner.health, at, false)
                .is_some()
                || inner.jobs.values().any(|job| {
                    job.provider
                        .as_ref()
                        .is_some_and(|p| p.binding().payment.account() == Some(CODEX))
                })
            {
                return Ok(None);
            }
            let projects = inner
                .settings
                .bindings
                .values()
                .filter(|b| {
                    !b.disabled
                        && b.payment.account() == Some(CODEX)
                        && matches!(b.endpoint, Endpoint::Codex { .. })
                        && b.payment.validate("codex", at).is_ok()
                })
                .flat_map(|b| b.projects.iter().cloned())
                .collect::<BTreeSet<_>>();
            (inner.configuration.child_token(), projects)
        };
        if active.is_empty()
            || !active.iter().any(|p| {
                self.db.view(p).is_ok_and(|v| {
                    !v.paused
                        && v.spec.allowed_providers.contains("codex")
                        && self.db.charter(p).is_ok_and(|c| {
                            c.current()
                                .execution_grant(&self.db.identity().id(), at)
                                .is_ok()
                        })
                })
            })
        {
            return Ok(None);
        }
        let grant = self
            .db
            .local::<Authorization>(&format!("account-authorization/{CODEX}"))?;
        if !grant.is_some_and(|g| {
            g.provider == "codex"
                && g.payment.account() == Some(CODEX)
                && g.payment.validate("codex", at).is_ok()
        }) {
            return Ok(None);
        }
        let previous = reading(&self.db, CODEX)?;
        if let Some(old) = &previous
            && old.fresh(at)
            && self.db.account_usage(CODEX)?.tokens.updated < old.at
        {
            return Ok(None);
        }
        Ok(Some(PendingCheck {
            configuration,
            last_reading: previous.map(|v| v.at),
        }))
    }

    // Never start a provider from a path supplied by a settings import.
    async fn refresh_subscription(&self) -> Result<()> {
        let Some(PendingCheck {
            configuration,
            last_reading,
        }) = self.subscription_due(now())?
        else {
            return Ok(());
        };
        let Endpoint::Codex { executable, home } = self.codex_endpoint()? else {
            unreachable!()
        };
        let status = tokio::select! {
            biased;
            _=self.stop.cancelled()=>return Ok(()),
            _=configuration.cancelled()=>return Ok(()),
            result=kithrail_providers::codex_status(&executable, &home)=>result?,
        };
        let state = self.state.lock();
        if !configuration.is_cancelled()
            && state.settings.contribution.enabled
            && reading(&self.db, CODEX)?.map(|v| v.at) == last_reading
        {
            self.observe_limits(CODEX, &status)?;
        }
        Ok(())
    }

    pub(crate) async fn watch_subscription(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _=self.stop.cancelled()=>return,
                _=tick.tick()=>{}
            }
            if self.refresh_subscription().await.is_err() {
                // Retain the prior timestamp. The display marks it stale,
                // and the provider itself must still pass live admission.
                tracing::debug!("included allowance check unavailable");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    fn binding(id: &str) -> Binding {
        Binding {
            id: id.into(),
            endpoint: Endpoint::Codex {
                executable: "/example".into(),
                home: "/sample".into(),
            },
            payment: Payment::Included {
                account: CODEX.into(),
                overages_disabled: true,
                expires: now() + 3600,
            },
            model: id.into(),
            family: "Test".into(),
            context: 8192,
            skills: ["plan".into()].into(),
            projects: ["sample".into()].into(),
            disabled: false,
        }
    }

    #[test]
    fn percent_windows_constrain_all_siblings_without_refunding_calls() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let ledger = Allowance {
            capacity: 100,
            spent: 3,
            ..Default::default()
        };
        db.configure_allowance(CODEX, ledger.clone())?;
        let a = binding("alpha");
        let b = binding("beta");
        let pressure = quote(&db, &a, false)?.1.scarcity;
        let mut status = CodexStatus {
            authenticated: true,
            included: true,
            primary: Some(10),
            secondary: Some(67),
            ..Default::default()
        };
        rt.observe_limits(CODEX, &status)?;
        for model in [&a, &b] {
            let (cost, funding) = quote(&db, model, false)?;
            assert_eq!(cost.units, 1);
            assert!(funding.scarcity > pressure);
        }
        status.secondary = Some(90);
        rt.observe_limits(CODEX, &status)?;
        let snapshot = rt.account_status(CODEX)?;
        assert_eq!(snapshot["usage"]["routine"], false);
        assert_eq!(snapshot["usage"]["directed"], true);
        for model in [&a, &b] {
            assert!(exposure(&db, model, false).is_err());
            assert!(exposure(&db, model, true).is_ok());
        }
        status.primary = Some(95);
        rt.observe_limits(CODEX, &status)?;
        assert!(exposure(&db, &a, true).is_err());
        assert!(exposure(&db, &b, true).is_err());
        status.primary = Some(0);
        status.secondary = Some(0);
        status.included = false;
        rt.observe_limits(CODEX, &status)?;
        assert!(exposure(&db, &a, true).is_err());
        status.included = true;
        rt.observe_limits(CODEX, &status)?;
        assert!(exposure(&db, &b, false).is_ok());
        assert_eq!(db.allowance(CODEX)?, ledger);
        assert_eq!(db.account_usage(CODEX)?.tokens.calls, 0);
        assert!(rt.account_status("other")?["usage"]["subscription"].is_null());
        rt.withdraw_account(CODEX)?;
        assert!(reading(&db, CODEX)?.is_none());
        Ok(())
    }

    #[test]
    fn only_active_authorized_projects_poll_and_a_reset_only_requests_a_reading() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let mut spec = ProjectSpec::observe("Sample", "Share one allowance");
        spec.allowed_providers.insert("codex".into());
        let project = db.create(spec.clone())?;
        let mut settings = Settings::default();
        settings.contribution.enabled = true;
        settings
            .projects
            .insert(project.clone(), Assignment::new(spec));
        let payment = binding("alpha").payment;
        for id in ["alpha", "beta"] {
            let mut b = binding(id);
            b.projects = [project.clone()].into();
            b.payment = payment.clone();
            settings.bindings.insert(b.id.clone(), b);
        }
        let at = now();
        let ledger = Allowance {
            capacity: 3,
            spent: 3,
            ..Default::default()
        };
        rt.apply_account(
            settings,
            None,
            Some((
                Authorization {
                    provider: "codex".into(),
                    payment,
                },
                ledger.clone(),
            )),
        )?;
        // An initial health reading is mandatory even for read-only checks.
        {
            let mut state = rt.state.lock();
            state.health = Health::default();
        }
        assert!(rt.subscription_due(at)?.is_none());
        rt.state.lock().health = Health {
            total_mib: 16384,
            free_mib: 8192,
            on_ac: Some(true),
            ..Default::default()
        };
        assert!(rt.subscription_due(at)?.is_some());
        let old = Reading {
            at,
            status: CodexStatus {
                authenticated: true,
                included: false,
                primary: Some(100),
                resets_at: Some(at + 60),
                ..Default::default()
            },
        };
        db.set_local(&format!("limits/account/{CODEX}"), &old)?;
        assert!(rt.subscription_due(at + 59)?.is_none());
        let pending = rt.subscription_due(at + 60)?.unwrap();
        assert_eq!(pending.last_reading, Some(at));
        db.pause_owned(true)?;
        assert!(rt.subscription_due(at + 60)?.is_none());
        db.pause_owned(false)?;
        assert!(rt.subscription_due(at + 60)?.is_some());
        // A fresh, favorable report does not refill the owner's local limit.
        rt.observe_limits(
            CODEX,
            &CodexStatus {
                authenticated: true,
                included: true,
                primary: Some(0),
                ..Default::default()
            },
        )?;
        for b in rt.settings().bindings.values() {
            assert!(exposure(&db, b, true).is_err());
        }
        assert_eq!(db.allowance(CODEX)?, ledger);
        rt.withdraw_account(CODEX)?;
        assert!(pending.configuration.is_cancelled());
        assert!(rt.subscription_due(at + FRESH_SECONDS + 2)?.is_none());
        Ok(())
    }

    #[test]
    fn old_and_future_reports_are_never_presented_as_live() {
        let mut reading = Reading {
            at: 1_000,
            status: CodexStatus::default(),
        };
        assert!(!reading.fresh(999));
        assert!(reading.fresh(1_000));
        assert!(reading.fresh(1_299));
        assert!(!reading.fresh(1_300));
        reading.status.resets_at = Some(1_200);
        reading.status.secondary_resets_at = Some(1_100);
        assert!(reading.fresh(1_099));
        assert!(!reading.fresh(1_100));
    }
}
