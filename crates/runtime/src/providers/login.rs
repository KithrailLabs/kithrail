//! Compare only the login label the local CLI reports through its supported
//! status interface. Credential rotation within a login is not a new agent.
//! Labels are never logged or put into a project, authorization or receipt.
use super::*;
use kithrail_providers::{Adapter, LoginCheck};
use kithrail_store::SubscriberCheck;

pub(super) enum Use {
    Inspect,
    Setup(Arc<Mutex<Option<Id>>>),
    Assigned,
}

pub(super) fn guard(db: &Store, provider: &str, alias: &str, mode: Use) -> LoginCheck {
    let db = db.clone();
    let provider = provider.to_owned();
    let alias = alias.to_owned();
    Arc::new(move |label| {
        let label = label.map(str::trim);
        ensure!(
            label.is_none_or(|s| !s.is_empty()
                && s.len() <= 512
                && !s.chars().any(char::is_control)),
            "provider returned an invalid login label"
        );
        let tag = if provider == "cursor" {
            let Some(user) = label else {
                // Legacy and service keys may be used with a separately
                // authorized hard cap. They have no personal owner signal.
                ensure!(
                    db.local::<Id>(&format!("provider-login/{alias}"))?
                        .is_none(),
                    "Cursor no longer reports the approved owner. Withdraw that account first"
                );
                return Ok(());
            };
            let id = user.parse::<u64>().context("invalid Cursor owner")?;
            ensure!(
                (1..=9_007_199_254_740_991).contains(&id) && id.to_string() == user,
                "invalid Cursor owner"
            );
            // Deliberately independent of the alias and credential version.
            db.identity().local_commitment("cursor-user/v1", &id)
        } else {
            // A CLI may legitimately have no email. Bind that state as well.
            // Never let a missing field bypass an existing positive match.
            db.identity().local_commitment(
                "provider-login/v1",
                &(&provider, &alias, label.map(str::to_ascii_lowercase)),
            )
        };
        let operation = match mode {
            Use::Inspect | Use::Setup(_) => SubscriberCheck::Inspect,
            Use::Assigned => SubscriberCheck::Assigned,
        };
        db.check_subscriber(&alias, &provider, &tag, operation)?;
        if let Use::Setup(saved) = &mode {
            *saved.lock() = Some(tag);
        }
        Ok(())
    })
}

pub(crate) fn adapter(db: &Store, b: &Binding) -> Result<Adapter> {
    if matches!(
        &b.endpoint,
        Endpoint::Codex { .. } | Endpoint::ClaudeCode { .. } | Endpoint::Cursor { .. }
    ) {
        let account = b.payment.account().context("missing owner subscription")?;
        let verify = guard(db, b.endpoint.kind(), account, Use::Assigned);
        return Adapter::checked(b.clone(), Some(verify));
    }
    Adapter::new(b.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;
    #[test]
    fn a_cursor_user_cannot_duplicate_allowances_or_inherit_another_persons_agents() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("test"), Identity::generate())?;
        let alias = "home";
        let pending = Arc::new(Mutex::new(None));
        let inspect = guard(&db, "cursor", alias, Use::Setup(pending.clone()));
        let check = guard(&db, "cursor", alias, Use::Assigned);
        let duplicate = guard(&db, "cursor", "second-alias", Use::Inspect);
        db.set_local("account-authorization/home", &json!({"provider":"cursor"}))?;
        assert!(check(Some("314159265")).is_err());
        inspect(Some("314159265"))?;
        let tag = pending.lock().clone().unwrap();
        assert!(valid_hash(&tag) && !tag.contains("314159265"));
        db.check_subscriber(alias, "cursor", &tag, SubscriberCheck::Enroll)?;
        check(Some("314159265"))?;
        assert!(duplicate(Some("314159265")).is_err());
        assert!(check(None).is_err());
        assert!(check(Some("314159266")).is_err());
        assert!(check(Some("0314159265")).is_err());
        db.withdraw_account(alias, &json!({}))?;
        assert!(check(Some("314159265")).is_err());
        duplicate(Some("314159265"))?;
        inspect(Some("314159266"))?;
        assert_ne!(pending.lock().as_ref(), Some(&tag));
        Ok(())
    }
    #[test]
    fn account_replacement_needs_withdrawal_before_any_more_jobs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("profile"), Identity::generate())?;
        for (provider, alias) in [("claude", CLAUDE_PERSONAL), ("codex", "codex-included")] {
            let login = format!("provider-login/{alias}");
            let approval = format!("account-authorization/{alias}");
            let check = guard(&db, provider, alias, Use::Assigned);
            let inspect = guard(&db, provider, alias, Use::Inspect);
            let pending = Arc::new(Mutex::new(None));
            let enroll = guard(&db, provider, alias, Use::Setup(pending.clone()));
            let a = Some("Account@fixture.invalid");
            let b = Some("Other@fixture.invalid");
            inspect(a)?;
            inspect(b)?;
            enroll(a)?;
            assert!(db.local::<Id>(&login)?.is_none());
            assert!(check(a).is_err());
            let tag = pending.lock().clone().unwrap();
            assert!(valid_hash(&tag));
            db.check_subscriber(alias, provider, &tag, SubscriberCheck::Enroll)?;
            db.set_local(&approval, &json!({"provider":provider}))?;
            check(Some("account@fixture.invalid"))?;
            let denied = check(b).unwrap_err().to_string();
            assert!(denied.contains("login changed") && !denied.contains("fixture"));
            assert!(check(None).is_err());
            assert!(inspect(b).is_err());
            assert_eq!(db.local::<Id>(&login)?, Some(tag));
            db.withdraw_account(alias, &json!({}))?;
            assert!(db.local::<Id>(&login)?.is_none());
            assert!(check(b).is_err());
            db.set_local(&approval, &json!({"provider":provider}))?;
            check(b)?;
            assert!(check(a).is_err());
            assert!(check(Some("bad\nlabel")).is_err());
        }
        Ok(())
    }
}
