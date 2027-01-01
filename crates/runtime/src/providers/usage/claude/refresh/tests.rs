//! Fake discovery only. Never start Claude Code or access a provider account.
use super::*;
use kithrail_identity::Identity;
use kithrail_providers::AvailableModel;
use kithrail_store::Exposure;

const LABEL: &str = "operator@fixture.invalid";
const OPUS: &str = "claude-opus-5";

fn blocked() -> RateSignal {
    RateSignal {
        scope: LimitScope::SevenDayOpus,
        state: LimitState::Warning,
        used: None,
        resets_at: None,
    }
}

fn allowed() -> RateSignal {
    RateSignal {
        scope: LimitScope::SevenDayOpus,
        state: LimitState::Allowed,
        used: Some(17),
        resets_at: Some(now() + 3600),
    }
}

fn catalog(name: &str) -> Catalog {
    Catalog {
        provider: "claude".into(),
        models: vec![AvailableModel {
            id: name.into(),
            images: false,
            context: 8192,
        }],
        limits: None,
        cursor: None,
    }
}

fn open(home: &std::path::Path, who: Identity) -> Result<Arc<Runtime>> {
    let rt = Runtime::new(Store::open(home.join("data"), who)?, home.into(), None)?;
    rt.state.lock().health = Health {
        free_mib: 16384,
        total_mib: 32768,
        on_ac: Some(true),
        idle_secs: Some(3600),
        ..Default::default()
    };
    Ok(rt)
}

fn grant(rt: &Runtime) -> Result<Id> {
    let mut spec = ProjectSpec::observe("Timetable", "River passenger routes");
    spec.allowed_providers.insert("claude".into());
    let p = rt.db.create(spec.clone())?;
    let payment = Payment::Included {
        account: CLAUDE_PERSONAL.into(),
        overages_disabled: true,
        expires: now() + 7200,
    };
    rt.authorize(
        Source {
            provider: "claude".into(),
            account: CLAUDE_PERSONAL.into(),
        },
        payment.clone(),
        Allowance {
            capacity: 8,
            ..Default::default()
        },
        false,
    )?;
    login::guard(&rt.db, "claude", CLAUDE_PERSONAL, login::Use::Assigned)(Some(LABEL))?;
    let binding = Binding {
        generation: None,
        endpoint: Endpoint::ClaudeCode {
            home: rt.home.clone(),
        },
        payment,
        id: "opus".into(),
        model: OPUS.into(),
        family: "Claude".into(),
        context: 8192,
        projects: [p.clone()].into(),
        skills: ["plan".into()].into(),
        disabled: false,
    };
    rt.configure(Settings {
        contribution: Contribution {
            enabled: true,
            ..Default::default()
        },
        projects: Map::from([(p.clone(), Assignment::new(spec))]),
        bindings: Map::from([(binding.id.clone(), binding)]),
        ..Default::default()
    })?;
    observe(&rt.db, blocked(), now() - FRESH_SECONDS - 10)?;
    Ok(p)
}

async fn unavailable(_: LoginCheck, _: Stream) -> Result<Catalog> {
    panic!("unauthorized background catalog check");
}

#[tokio::test]
async fn scoped_refresh_can_restore_capacity_but_never_reconcile_an_unknown_call() -> Result<()> {
    let root = tempfile::tempdir()?;
    let rt = open(root.path(), Identity::generate())?;
    grant(&rt)?;
    let db = &rt.db;
    let other = RateSignal {
        scope: LimitScope::SevenDaySonnet,
        state: LimitState::Rejected,
        ..blocked()
    };
    observe(db, other, now() - FRESH_SECONDS - 10)?;
    let held = db.reserve_for(
        CLAUDE_PERSONAL,
        "unknown".into(),
        Exposure {
            units: 1,
            micros: 0,
        },
        true,
        Some(digest("unconfirmed plan")),
    )?;
    let receipts = db.billing_history(CLAUDE_PERSONAL, None)?;
    assert!(pressure(db, OPUS, &held, true, now()).is_err());
    rt.probe_claude(|login, send| async move {
        login(Some(LABEL))?;
        send(Update::ClaudeWindow { signal: allowed() });
        send(Update::ClaudeWindow {
            signal: RateSignal {
                scope: other.scope,
                ..allowed()
            },
        });
        Ok(catalog(OPUS))
    })
    .await?;
    assert!(pressure(db, OPUS, &held, false, now()).is_ok());
    assert_eq!(read(db)?[&other.scope].signal, other);
    assert_eq!(db.allowance(CLAUDE_PERSONAL)?, held);
    assert_eq!(db.billing_history(CLAUDE_PERSONAL, None)?, receipts);
    assert_eq!(db.account_usage(CLAUDE_PERSONAL)?.tokens.calls, 0);
    Ok(())
}

#[tokio::test]
async fn incomplete_or_ambiguous_catalogs_cannot_release_an_unquantified_warning() -> Result<()> {
    let root = tempfile::tempdir()?;
    let rt = open(root.path(), Identity::generate())?;
    grant(&rt)?;
    for case in [
        "missing",
        "no-reset",
        "no-use",
        "expired-reset",
        "late-reset",
        "wrong-model",
        "no-login",
        "different-login",
        "duplicate",
        "failed",
        "paused",
    ] {
        rt.db.remove_local(LAST)?;
        let running = rt.clone();
        rt.probe_claude(|login, send| async move {
            match case {
                "different-login" => login(Some("other@fixture.invalid"))?,
                "no-login" => login(None)?,
                _ => login(Some(LABEL))?,
            }
            let mut signal = allowed();
            match case {
                "missing" => return Ok(catalog(OPUS)),
                "no-reset" => signal.resets_at = None,
                "no-use" => signal.used = None,
                "expired-reset" => signal.resets_at = Some(now() - 1),
                "late-reset" => signal.resets_at = Some(now() + 700_000),
                "duplicate" => send(Update::ClaudeWindow { signal }),
                "paused" => running.state.lock().settings.contribution.enabled = false,
                _ => {}
            }
            send(Update::ClaudeWindow { signal });
            if case == "failed" {
                bail!("interrupted initialization");
            }
            Ok(catalog(if case == "wrong-model" {
                "claude-sonnet-5"
            } else {
                OPUS
            }))
        })
        .await?;
        assert!(rt.db.local::<u64>(LAST)?.is_some(), "{case}");
        assert_eq!(read(&rt.db)?[&blocked().scope].signal, blocked(), "{case}");
    }
    Ok(())
}

#[tokio::test]
async fn fresh_shared_limits_hold_the_recovering_family_and_its_siblings() -> Result<()> {
    for shared in [
        RateSignal {
            scope: LimitScope::FiveHour,
            ..blocked()
        },
        RateSignal {
            scope: LimitScope::FiveHour,
            used: Some(100),
            ..allowed()
        },
    ] {
        let root = tempfile::tempdir()?;
        let rt = open(root.path(), Identity::generate())?;
        grant(&rt)?;
        let ledger = rt.db.allowance(CLAUDE_PERSONAL)?;
        let sibling = "claude-sonnet-5";
        assert!(pressure(&rt.db, sibling, &ledger, true, now()).is_ok());
        rt.probe_claude(|login, send| async move {
            login(Some(LABEL))?;
            send(Update::ClaudeWindow { signal: allowed() });
            send(Update::ClaudeWindow { signal: shared });
            Ok(catalog(OPUS))
        })
        .await?;
        let samples = read(&rt.db)?;
        assert_eq!(samples[&blocked().scope].signal, blocked());
        assert_eq!(samples[&shared.scope].signal, shared);
        assert!(pressure(&rt.db, sibling, &ledger, true, now()).is_err());
    }
    Ok(())
}

#[tokio::test]
async fn a_failed_initialization_can_only_tighten_a_blocked_window() -> Result<()> {
    let root = tempfile::tempdir()?;
    let rt = open(root.path(), Identity::generate())?;
    grant(&rt)?;
    let overage = RateSignal {
        scope: LimitScope::Account,
        state: LimitState::Overage,
        ..blocked()
    };
    rt.probe_claude(|login, send| async move {
        login(Some(LABEL))?;
        send(Update::ClaudeWindow { signal: allowed() });
        send(Update::ClaudeWindow { signal: overage });
        bail!("subscription initialization rejected")
    })
    .await?;
    let samples = read(&rt.db)?;
    assert_eq!(samples[&blocked().scope].signal, blocked());
    assert_eq!(samples[&LimitScope::Account].signal, overage);
    rt.db.remove_local(LAST)?;
    rt.probe_claude(unavailable).await?;
    Ok(())
}

#[tokio::test]
async fn failed_probe_is_throttled_across_restart_and_grant_changes_stop_refresh() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = Identity::generate();
    let rt = open(root.path(), owner.clone())?;
    rt.probe_claude(unavailable).await?;
    let p = grant(&rt)?;
    rt.probe_claude(|login, _| async move {
        login(Some(LABEL))?;
        bail!("catalog unavailable")
    })
    .await?;
    assert!(rt.db.local::<u64>(LAST)?.is_some());
    drop(rt);
    let rt = open(root.path(), owner)?;
    rt.probe_claude(unavailable).await?;
    rt.db.set_local(LAST, &(now() - INTERVAL))?;
    assert!(eligible(&rt.db, &rt.state.lock(), &rt.home, now())?.is_some());
    let login = format!("provider-login/{CLAUDE_PERSONAL}");
    let tag = rt.db.local::<Id>(&login)?.unwrap();
    rt.db.remove_local(&login)?;
    rt.probe_claude(unavailable).await?;
    assert!(rt.db.local::<Id>(&login)?.is_none());
    rt.db.set_local(&login, &tag)?;
    let approval = format!("account-authorization/{CLAUDE_PERSONAL}");
    let auth = rt.db.local::<Authorization>(&approval)?.unwrap();
    rt.db.remove_local(&approval)?;
    rt.probe_claude(unavailable).await?;
    rt.db.set_local(&approval, &auth)?;
    rt.state.lock().settings.contribution.enabled = false;
    rt.probe_claude(unavailable).await?;
    rt.state.lock().settings.contribution.enabled = true;
    rt.db.invite(
        &p,
        Grant {
            device: Identity::generate().device(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    rt.probe_claude(unavailable).await?;
    assert_eq!(read(&rt.db)?[&blocked().scope].signal, blocked());
    Ok(())
}
