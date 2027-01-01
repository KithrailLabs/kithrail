//! A blocked included subscription can receive an explicit new window during
//! Claude Code catalog initialization. This path never selects a model,
//! sends a generation, enrolls a login or edits the allowance.
use super::*;
use kithrail_providers::{LoginCheck, Stream};
use std::sync::atomic::AtomicBool;

#[cfg(test)]
mod tests;

const LAST: &str = "claude-window-probe/v1";
const INTERVAL: u64 = 30 * 60;
const TIMEOUT: u64 = 15;

#[derive(PartialEq, Eq)]
struct Check {
    revision: Id,
    models: BTreeMap<LimitScope, BTreeSet<Id>>,
}

fn eligible(db: &Store, state: &Inner, home: &std::path::Path, at: u64) -> Result<Option<Check>> {
    let rules = &state.settings.contribution;
    if state.offer.is_some()
        || !state.fresh_reading(at)
        || rules.blocked(&state.health, at, false).is_some()
        || rules.provider_slots.paused("claude")
        || state.jobs.values().any(|j| {
            j.provider
                .as_ref()
                .is_some_and(|p| p.binding().payment.account() == Some(CLAUDE_PERSONAL))
        })
    {
        return Ok(None);
    }
    let samples = read(db)?;
    if samples.is_empty()
        || samples
            .values()
            .any(|s| s.at > at || (s.live(at) && s.signal.state == LimitState::Overage))
    {
        return Ok(None);
    }
    let Some(tag) = db
        .local::<Id>(&format!("provider-login/{CLAUDE_PERSONAL}"))?
        .filter(|tag| valid_hash(tag))
    else {
        return Ok(None);
    };
    let Some(auth) =
        db.local::<Authorization>(&format!("account-authorization/{CLAUDE_PERSONAL}"))?
    else {
        return Ok(None);
    };
    let allowance = db.allowance(CLAUDE_PERSONAL)?;
    let until = at.saturating_add(TIMEOUT);
    if auth.provider != "claude"
        || !matches!(auth.payment, Payment::Included { .. })
        || auth.payment.account() != Some(CLAUDE_PERSONAL)
        || auth.payment.validate("claude", until).is_err()
        || allowance.cap_micros != 0
        || allowance.batch.is_some()
        || allowance.outstanding.values().any(|e| e.micros != 0)
        || allowance.start > at
        || allowance.reset.is_some_and(|end| end <= until)
        || allowance.available(at, true).units == 0
        || !db.compute_available()?
    {
        return Ok(None);
    }
    let blocked = samples
        .values()
        .filter(|s| {
            s.signal.scope.minutes().is_some()
                && s.signal.resets_at.is_none()
                && at.saturating_sub(s.at) >= FRESH_SECONDS
                && (!s.allows(&allowance, true, at)
                    || (allowance.available(at, false).units > 0
                        && !s.allows(&allowance, false, at)))
        })
        .map(|s| s.signal.scope)
        .collect::<Vec<_>>();
    if blocked.is_empty() {
        return Ok(None);
    }

    let node = db.identity().id();
    let mut models = BTreeMap::<LimitScope, BTreeSet<Id>>::new();
    for binding in state.settings.bindings.values().filter(|b| {
        matches!(&b.endpoint, Endpoint::ClaudeCode {home: bound} if bound == home)
            && b.payment == auth.payment
            && !b.disabled
            && state.adapters.contains_key(&b.id)
            && blocked.iter().any(|scope| scope.applies_to(&b.model))
    }) {
        // Recheck the sole-owner restriction even for an existing binding.
        // Inviting another machine can revoke it without a settings update.
        let assigned = binding.projects.iter().any(|p| {
            let Some(a) = state.settings.projects.get(p) else {
                return false;
            };
            state.focus.policy.projects.includes(p)
                && !a.scoped(binding).skills.is_empty()
                && db.view(p).is_ok_and(|v| {
                    !v.paused && a.covers(&v) && workflow::permitted(&state.settings, &v, binding)
                })
                && db.charter(p).is_ok_and(|c| {
                    personal_allowed(&binding.endpoint, c.current(), &node)
                        && c.current().execution_grant(&node, until).is_ok()
                })
        });
        if assigned {
            for scope in blocked.iter().filter(|s| s.applies_to(&binding.model)) {
                models
                    .entry(*scope)
                    .or_default()
                    .insert(binding.model.clone());
            }
        }
    }
    Ok((!models.is_empty()).then(|| Check {
        revision: digest(&(tag, auth, allowance, samples)),
        models,
    }))
}

impl Runtime {
    pub(in crate::providers::usage) async fn refresh_blocked_claude(&self) -> Result<()> {
        self.probe_claude(|login, observer| async move {
            // Only the canonical local profile, never an imported executable,
            // the Messages endpoint or a provider's generation interface.
            Endpoint::ClaudeCode {
                home: self.home.clone(),
            }
            .discover_observed(CLAUDE_PERSONAL, Some(&login), Some(observer))
            .await
        })
        .await
    }

    async fn probe_claude<F: std::future::Future<Output = Result<Catalog>>>(
        &self,
        inspect: impl FnOnce(LoginCheck, Stream) -> F,
    ) -> Result<()> {
        let start = now();
        let (check, configuration) = {
            let state = self.state.lock();
            if self.stop.is_cancelled()
                || self
                    .db
                    .local::<u64>(LAST)?
                    .is_some_and(|last| start.saturating_sub(last) < INTERVAL)
            {
                return Ok(());
            }
            let Some(check) = eligible(&self.db, &state, &self.home, start)? else {
                return Ok(());
            };
            // Also bound failed, interrupted and restarted probes.
            self.db.set_local(LAST, &start)?;
            (check, state.configuration.child_token())
        };
        let verify = login::guard(&self.db, "claude", CLAUDE_PERSONAL, login::Use::Inspect);
        let matched = Arc::new(AtomicBool::new(false));
        let checked = matched.clone();
        let login: LoginCheck = Arc::new(move |label| {
            ensure!(
                label.is_some(),
                "Claude Code did not confirm the existing subscriber"
            );
            verify(label)?;
            checked.store(true, Ordering::Release);
            Ok(())
        });
        let signals = Arc::new(Mutex::new(Vec::new()));
        let capture = signals.clone();
        let observer: Stream = Arc::new(move |event| {
            if let Update::ClaudeWindow { signal } = event {
                capture.lock().push(signal);
            }
        });
        let result = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Ok(()),
            _ = configuration.cancelled() => return Ok(()),
            result = tokio::time::timeout(Duration::from_secs(TIMEOUT), inspect(login, observer)) => result,
        };
        if !matched.load(Ordering::Acquire) {
            return Ok(());
        }
        let signals = std::mem::take(&mut *signals.lock());
        let state = self.state.lock();
        let at = now();
        if signals.is_empty()
            || self.stop.is_cancelled()
            || configuration.is_cancelled()
            || eligible(&self.db, &state, &self.home, at)?.as_ref() != Some(&check)
        {
            return Ok(());
        }
        // A rejected initialization may tighten restrictions. Nothing it
        // reported can authorize resumption, even if an earlier frame did.
        if signals.iter().any(|s| s.denied()) {
            return self.observe_claude_catalog(&signals, start, false);
        }
        let Ok(Ok(catalog)) = result else {
            return Ok(());
        };
        let mut previous = read(&self.db)?;
        let allowance = self.db.allowance(CLAUDE_PERSONAL)?;
        let ordinary = WindowPolicy {
            reserve: allowance.reserve_percent,
            emergency: allowance.emergency_percent,
            urgent: false,
        };
        let directed = WindowPolicy {
            urgent: true,
            ..ordinary
        };
        // A new shared limit also applies to siblings outside this probe.
        // Tighten via normal observations, without supplying a previously
        // unknown expiry for a hold unless its recovery is verified below.
        for mut signal in signals.iter().copied() {
            if signal.resets_at.is_some_and(|end| end <= at) {
                continue;
            }
            let old = previous.get(&signal.scope).filter(|s| s.live(at));
            if [ordinary, directed].into_iter().any(|policy| {
                !policy.allows_claude(signal, at)
                    && old.is_none_or(|s| s.allows(&allowance, policy.urgent, at))
            }) {
                if old.is_some_and(|s| {
                    s.signal.resets_at.is_none() && !s.allows(&allowance, false, at)
                }) {
                    signal.resets_at = None;
                }
                self.observe_claude_limit(signal)?;
                previous = read(&self.db)?;
            }
        }
        let unique = |scope| signals.iter().filter(|s| s.scope == scope).count() == 1;
        let confirmed = signals
            .iter()
            .copied()
            .filter(|signal| {
                let Some(models) = check.models.get(&signal.scope) else {
                    return false;
                };
                unique(signal.scope)
                    && previous
                        .get(&signal.scope)
                        .is_some_and(|old| old.can_replace(*signal, start, at))
                    && catalog.models.iter().any(|m| models.contains(&m.id))
                    // A favorable family reading cannot override a new shared
                    // warning. Other families' private windows are unrelated.
                    && signals.iter().all(|other| {
                        other.scope == signal.scope
                            || !models.iter().any(|m| other.scope.applies_to(m))
                            || (unique(other.scope)
                                && other.state == LimitState::Allowed
                                && other.used.is_some()
                                && ordinary.allows_claude(*other, at))
                    })
            })
            .collect::<Vec<_>>();
        if !confirmed.is_empty() {
            self.observe_claude_catalog(&confirmed, start, true)?;
            self.wake.notify_one();
        }
        Ok(())
    }
}
