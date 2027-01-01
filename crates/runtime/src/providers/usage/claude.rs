//! Claude Code reports one optional window at a time. Keep its small, closed
//! set of signals in the device ledger. No CLI messages or account labels.
use super::*;
use kithrail_providers::{LimitScope, LimitState, RateSignal};
use std::collections::BTreeMap;

#[cfg(unix)]
mod refresh;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    at: u64,
    signal: RateSignal,
    // Retain the strongest known reading even through an unquantified warning.
    peak: Option<u8>,
}

type Samples = BTreeMap<LimitScope, Sample>;

#[derive(Serialize)]
pub(super) struct Window {
    at: u64,
    #[serde(flatten)]
    signal: RateSignal,
    active: bool,
    clock_valid: bool,
    routine: bool,
    directed: bool,
}

fn read(db: &Store) -> Result<Samples> {
    let samples = db
        .local::<Samples>(&format!("limits/account/{CLAUDE_PERSONAL}"))?
        .unwrap_or_default();
    for (scope, sample) in &samples {
        let s = sample.signal;
        ensure!(
            *scope == s.scope
                && sample.peak.is_none_or(|u| u <= 100)
                && s.used.is_none_or(|u| Some(u) == sample.peak)
                && s.resets_at
                    .is_none_or(|end| end > sample.at && end <= 253_402_300_799)
                && (s.state != LimitState::Overage || *scope == LimitScope::Account),
            "invalid local Claude Code window"
        );
    }
    Ok(samples)
}

impl Sample {
    fn can_replace(self, incoming: RateSignal, start: u64, at: u64) -> bool {
        self.at < start
            && start <= at
            && self.signal.scope == incoming.scope
            && self.signal.state != LimitState::Overage
            && self.signal.resets_at.is_none()
            && incoming.state == LimitState::Allowed
            && incoming.used.is_some()
            && incoming
                .resets_at
                .zip(incoming.scope.minutes())
                .is_some_and(|(end, minutes)| end > at && end - at <= minutes * 60)
    }

    fn live(self, now: u64) -> bool {
        self.signal.resets_at.is_none_or(|end| now < end)
    }

    fn allows(self, ledger: &Allowance, urgent: bool, at: u64) -> bool {
        at >= self.at
            && WindowPolicy {
                reserve: ledger.reserve_percent,
                emergency: ledger.emergency_percent,
                urgent,
            }
            .allows_claude(self.signal, at)
    }

    fn merge(self, incoming: RateSignal, at: u64) -> Result<RateSignal> {
        ensure!(
            at >= self.at,
            "Claude Code observation clock moved backwards"
        );
        if !self.live(at) {
            return Ok(incoming);
        }
        let prior = self.signal;
        // Never free an unknown-duration rejection on a generic allowed
        // event. Require a verified catalog refresh or a known window expiry.
        if prior.denied() && !incoming.denied() {
            return Ok(prior);
        }
        let reset = match (prior.resets_at, incoming.resets_at) {
            (None, _) if prior.denied() => None,
            (_, None) if incoming.denied() => None,
            (a, b) => a.max(b),
        };
        let mut next = RateSignal {
            resets_at: reset,
            state: prior.state.max(incoming.state),
            used: self.peak.max(incoming.used),
            ..incoming
        };
        // An unquantified warning must not borrow a less restrictive old
        // percentage. Require a subsequent concrete reading in that scope.
        if !next.denied()
            && incoming.used.is_none()
            && (incoming.state == LimitState::Warning
                || (prior.used.is_none() && prior.state == LimitState::Warning))
        {
            next.used = None;
        }
        Ok(next)
    }
}

// The runtime serializes this update against account withdrawal and admission.
fn observe(db: &Store, signal: RateSignal, at: u64) -> Result<()> {
    store(db, signal, at, None)
}

fn store(db: &Store, mut signal: RateSignal, at: u64, refresh: Option<u64>) -> Result<()> {
    ensure!(
        signal.used.is_none_or(|u| u <= 100)
            && signal
                .resets_at
                .is_none_or(|end| end > 0 && end <= 253_402_300_799)
            && (signal.state != LimitState::Overage || signal.scope == LimitScope::Account),
        "invalid Claude Code observation"
    );
    if signal.resets_at.is_some_and(|end| end <= at) {
        if !signal.denied() {
            return Ok(());
        }
        // An explicit denial with a stale time is still a denial.
        signal.resets_at = None;
    }
    let mut samples = read(db)?;
    let mut peak = signal.used;
    if let Some(old) = samples.get(&signal.scope) {
        // A new catalog from the same checked login may identify a previously
        // unknown reset. Never use this path for a reported overage, a generic
        // status, a conflicting window, or a delayed/concurrent response.
        let replaced = refresh.is_some_and(|start| old.can_replace(signal, start, at));
        if replaced {
            samples.insert(signal.scope, Sample { at, signal, peak });
            db.set_local(&format!("limits/account/{CLAUDE_PERSONAL}"), &samples)?;
            return Ok(());
        }
        signal = old.merge(signal, at)?;
        if old.live(at) {
            if signal == old.signal {
                return Ok(());
            }
            peak = old.peak.max(peak);
        }
    }
    samples.insert(signal.scope, Sample { at, signal, peak });
    db.set_local(&format!("limits/account/{CLAUDE_PERSONAL}"), &samples)?;
    Ok(())
}

impl Runtime {
    /// Called under the settings lock only after checking configuration,
    /// local account binding and CLI sign-in. Discovery grants no calls.
    pub(in crate::providers) fn observe_claude_catalog(
        &self,
        signals: &[RateSignal],
        started: u64,
        succeeded: bool,
    ) -> Result<()> {
        if signals.is_empty()
            || self
                .db
                .local::<Id>(&format!("provider-login/{CLAUDE_PERSONAL}"))?
                .is_none()
        {
            return Ok(());
        }
        let at = now();
        for signal in signals {
            // An ambiguous sequence or a failed initialization must not
            // make new capacity available.
            if !succeeded && !signal.denied() {
                continue;
            }
            let unique = signals.iter().filter(|s| s.scope == signal.scope).count() == 1;
            store(
                &self.db,
                *signal,
                at,
                (succeeded && unique).then_some(started),
            )?;
        }
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    pub(crate) fn observe_claude_limit(&self, signal: RateSignal) -> Result<()> {
        observe(&self.db, signal, now())?;
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

pub(super) fn summary(db: &Store, a: &Allowance, at: u64) -> Result<Vec<Window>> {
    Ok(read(db)?
        .into_values()
        .map(|sample| Window {
            at: sample.at,
            signal: sample.signal,
            active: sample.live(at),
            clock_valid: at >= sample.at,
            routine: sample.allows(a, false, at),
            directed: sample.allows(a, true, at),
        })
        .collect())
}

pub(super) fn pressure(
    db: &Store,
    model: &str,
    a: &Allowance,
    urgent: bool,
    at: u64,
) -> Result<u16> {
    let mut highest = 0;
    for sample in read(db)?
        .into_values()
        .filter(|s| s.live(at) && s.signal.scope.applies_to(model))
    {
        ensure!(
            sample.allows(a, urgent, at),
            "Claude Code included usage unavailable or reserved"
        );
        let s = sample.signal;
        let Some(used) = s.used else { continue };
        let window = s
            .resets_at
            .zip(s.scope.minutes())
            .and_then(|(end, mins)| Some((end.checked_sub(mins.checked_mul(60)?)?, end)));
        let cost =
            kithrail_scheduler::Funding::account(100 - u64::from(used), 100, window, at, false);
        highest = highest.max(cost.scarcity);
    }
    Ok(highest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use LimitScope::*;
    use LimitState::*;
    use kithrail_identity::Identity;

    const AT: u64 = 1_850_000_000;
    const OPUS: &str = "claude-opus-5";
    const SONNET: &str = "claude-sonnet-5";
    fn ledger() -> Allowance {
        Allowance {
            reserve_percent: 20,
            emergency_percent: 5,
            ..Default::default()
        }
    }
    fn signal(
        scope: LimitScope,
        state: LimitState,
        used: Option<u8>,
        reset: Option<u64>,
    ) -> RateSignal {
        RateSignal {
            scope,
            state,
            used,
            resets_at: reset,
        }
    }

    #[test]
    fn restart_and_withdrawal_preserve_the_right_boundaries() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("usage");
        let owner = Identity::generate();
        let db = Store::open(&path, owner.clone())?;
        let ledger = ledger();
        let opus = signal(SevenDayOpus, Rejected, None, Some(AT + 86_400));
        observe(&db, opus, AT)?;
        observe(&db, signal(SevenDayOpus, Allowed, Some(1), None), AT + 1)?;
        drop(db);
        let db = Store::open(&path, owner)?;
        assert!(pressure(&db, OPUS, &ledger, true, AT + 3).is_err());
        assert_eq!(pressure(&db, SONNET, &ledger, false, AT + 3)?, 0);
        assert!(pressure(&db, OPUS, &ledger, true, AT - 1).is_err());
        assert_eq!(pressure(&db, OPUS, &ledger, false, AT + 86_400)?, 0);
        assert!(!summary(&db, &ledger, AT + 86_400)?[0].active);
        observe(&db, signal(Account, Overage, None, None), AT + 5)?;
        observe(
            &db,
            signal(Account, Allowed, Some(0), Some(AT + 200)),
            AT + 6,
        )?;
        assert!(pressure(&db, SONNET, &ledger, true, AT + 900_000).is_err());
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let summary = serde_json::to_value(rt.account_summary(
            CLAUDE_PERSONAL,
            &ledger,
            Default::default(),
        )?)?;
        assert!(summary["subscription"].is_null());
        assert_eq!(summary["claude_windows"][0]["state"], "overage");
        assert_eq!(summary["claude_windows"][1]["scope"], "seven_day_opus");
        assert!(
            rt.observe_limits(CLAUDE_PERSONAL, &CodexStatus::default())
                .is_err()
        );
        db.withdraw_account(CLAUDE_PERSONAL, &())?;
        assert!(read(&db)?.is_empty());
        Ok(())
    }

    #[test]
    fn only_new_authenticated_complete_catalog_signals_can_refresh_an_unknown_hold() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let before = now() - 100;
        let valid = signal(SevenDayOpus, Allowed, Some(5), Some(before + 10_000));
        let denied = signal(SevenDayOpus, Rejected, None, None);
        rt.observe_claude_catalog(&[denied], before, false)?;
        assert!(read(&db)?.is_empty());
        db.set_local(
            &format!("provider-login/{CLAUDE_PERSONAL}"),
            &digest(&"test"),
        )?;
        observe(&db, denied, before)?;
        let held = || pressure(&db, OPUS, &ledger(), true, now()).is_err();
        for incomplete in [
            RateSignal {
                used: None,
                ..valid
            },
            RateSignal {
                resets_at: None,
                ..valid
            },
            RateSignal {
                resets_at: Some(now() + 700_000),
                ..valid
            },
        ] {
            rt.observe_claude_catalog(&[incomplete], before + 2, true)?;
            assert!(held());
        }
        rt.observe_claude_catalog(&[valid, valid], before + 2, true)?;
        rt.observe_claude_catalog(&[valid], before + 2, false)?;
        rt.observe_claude_catalog(&[valid], before, true)?;
        assert!(held());
        rt.observe_claude_catalog(&[valid], before + 2, true)?;
        assert!(!held());
        rt.observe_claude_catalog(&[signal(Account, Overage, None, None)], before + 3, false)?;
        assert!(held());
        rt.observe_claude_catalog(
            &[valid, signal(Account, Allowed, Some(0), Some(now() + 100))],
            now(),
            true,
        )?;
        assert!(held());
        Ok(())
    }

    #[test]
    fn sibling_limits_are_conservative_and_reserve_tapers_only_near_known_reset() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let ledger = ledger();
        let end = AT + 18_000;
        observe(&db, signal(FiveHour, Warning, Some(80), Some(end)), AT)?;
        let initial = pressure(&db, SONNET, &ledger, true, AT)?;
        assert!(initial > 0);
        assert!(pressure(&db, OPUS, &ledger, false, AT).is_err());
        assert!(pressure(&db, SONNET, &ledger, false, AT).is_err());
        observe(&db, signal(SevenDay, Allowed, Some(35), None), AT)?;
        assert_eq!(pressure(&db, SONNET, &ledger, true, AT)?, initial);
        observe(&db, signal(FiveHour, Warning, None, None), AT + 1)?;
        assert!(pressure(&db, SONNET, &ledger, true, AT + 1).is_err());
        observe(&db, signal(FiveHour, Allowed, None, None), AT + 2)?;
        assert!(pressure(&db, SONNET, &ledger, true, AT + 2).is_err());
        observe(&db, signal(FiveHour, Allowed, Some(40), None), AT + 3)?;
        assert!(pressure(&db, OPUS, &ledger, false, AT + 3).is_err());
        assert!(pressure(&db, OPUS, &ledger, true, AT + 3).is_ok());
        assert!(pressure(&db, OPUS, &ledger, false, end - 100)? < initial);
        observe(
            &db,
            signal(SevenDaySonnet, Allowed, Some(95), None),
            end - 1,
        )?;
        assert!(pressure(&db, SONNET, &ledger, true, end + 300).is_err());
        assert!(pressure(&db, OPUS, &ledger, false, end + 300).is_ok());
        observe(
            &db,
            signal(SevenDay, Rejected, None, Some(end - 1)),
            end + 300,
        )?;
        assert!(pressure(&db, OPUS, &ledger, true, end + 301).is_err());
        assert!(observe(&db, signal(SevenDay, Allowed, None, None), end + 250).is_err());
        assert!(observe(&db, signal(SevenDay, Overage, None, None), end + 301).is_err());
        assert!(observe(&db, signal(Account, Allowed, Some(101), None), end + 301).is_err());
        Ok(())
    }
}
