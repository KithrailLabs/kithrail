//! Interactive local credential management is separate from connection
//! testing, the subscription allowance and project permissions.
use super::*;
use kithrail_providers::{
    CursorAccount, CursorStatus, cursor_login, cursor_status, forget_cursor_login,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum CursorAccess {
    Status {
        account: Id,
    },
    Login {
        account: Id,
        days: u16,
        create_sdk_key: bool,
    },
    Renew {
        account: Id,
        expires_at: u64,
        days: u16,
        replace_sdk_key: bool,
    },
    Forget {
        account: Id,
        expires_at: u64,
        confirm_local_only: bool,
    },
}

pub(super) fn allow(account: &CursorAccount, payment: &Payment) -> Result<()> {
    if matches!(payment, Payment::Included { .. }) {
        ensure!(
            account.personal && account.binding.as_deref().is_some_and(valid_hash),
            "included work needs a personal Cursor user key and the current signed-in owner"
        );
    }
    if let Some(end) = account.expires_at {
        ensure!(
            matches!(payment, Payment::Included{expires,..} if *expires<=end),
            "browser login permits included calls only. Shorten access to fit the key lifetime"
        );
    }
    Ok(())
}

fn free(record: &Value) -> bool {
    record.get("authorization").is_some_and(Value::is_null)
        && record["models"].as_array().is_some_and(Vec::is_empty)
        && settled(record)
}

fn settled(record: &Value) -> bool {
    record["in_flight"].as_array().is_some_and(Vec::is_empty)
        && record["allowance"]["outstanding"]
            .as_object()
            .is_some_and(|holds| holds.is_empty())
}

impl Runtime {
    pub(super) fn check_sign_in(&self, s: &Source) -> Result<()> {
        ensure!(
            self.sign_in
                .lock()
                .as_ref()
                .is_none_or(|login| login.account != s.account),
            "finish changing the current provider login first"
        );
        Ok(())
    }

    fn can_renew_cursor(&self, account: &str, record: &Value) -> Result<bool> {
        let grant = &record["authorization"];
        Ok(!self.settings().contribution.enabled
            && settled(record)
            && grant["provider"] == "cursor"
            && grant["payment"]["kind"] == "included"
            && grant["payment"]["account"] == account
            && grant["payment"]["overages_disabled"] == true
            && record["allowance"]["cap_micros"] == 0
            && self
                .db
                .local::<Id>(&format!("provider-login/{account}"))?
                .is_some_and(|id| valid_hash(&id)))
    }

    fn check_cursor_alias(&self, account: &str, renew: bool) -> Result<()> {
        let record = self.account_status(account)?;
        if renew {
            ensure!(
                self.can_renew_cursor(account, &record)?,
                "pause contributions and settle outstanding calls before renewing an enrolled Cursor login"
            );
        } else {
            ensure!(
                free(&record),
                "withdraw this account and reconcile outstanding calls before changing its login"
            );
        }
        Ok(())
    }

    pub(crate) async fn cursor_access(&self, action: CursorAccess) -> Result<Value> {
        let account = match &action {
            CursorAccess::Login { account, .. }
            | CursorAccess::Renew { account, .. }
            | CursorAccess::Status { account }
            | CursorAccess::Forget { account, .. } => account.clone(),
        };
        Source {
            account: account.clone(),
            provider: "cursor".into(),
        }
        .check()?;
        if matches!(action, CursorAccess::Status { .. }) {
            let record = self.account_status(&account)?;
            let login = cursor_status(&account)?;
            let renewable = matches!(login, CursorStatus::Browser { .. })
                && self.can_renew_cursor(&account, &record)?;
            return Ok(json!({"login":login,"editable":free(&record),"renewable":renewable}));
        }
        let prior = match &action {
            CursorAccess::Renew { expires_at, .. } => Some(*expires_at),
            _ => None,
        };
        let token = self.stop.child_token();
        {
            let mut active = self.sign_in.lock();
            ensure!(active.is_none(), "a provider sign-in is already pending");
            self.check_cursor_alias(&account, prior.is_some())?;
            *active = Some(PendingLogin {
                account: account.clone(),
                token: token.clone(),
            });
        }
        let _guard = LoginGuard(&self.sign_in);
        match action {
            CursorAccess::Login {
                days,
                create_sdk_key: true,
                ..
            }
            | CursorAccess::Renew {
                days,
                replace_sdk_key: true,
                ..
            } => {
                let adapter = self.home.join("adapters/cursor");
                let mode = if prior.is_some() {
                    login::Use::Assigned
                } else {
                    login::Use::Inspect
                };
                let owner = login::guard(&self.db, "cursor", &account, mode);
                let reply = cursor_login(&adapter, &account, days, prior, &owner, &token, || {
                    self.check_cursor_alias(&account, prior.is_some())
                })
                .await?;
                Ok(json!({"login":reply,"editable":prior.is_none(),"renewable":prior.is_some()}))
            }
            CursorAccess::Forget {
                expires_at,
                confirm_local_only: true,
                ..
            } => {
                ensure!(expires_at > 0, "check the current browser credential first");
                forget_cursor_login(&account, expires_at)?;
                Ok(
                    json!({"login":{"state":"missing"},"editable":true,"renewable":false,"removed_locally":true,
                    "notice":"Revoke the Kithrail key in the provider dashboard. Local removal does not revoke it."}),
                )
            }
            _ => bail!("the owner must explicitly confirm the change to the Cursor key"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;
    use kithrail_providers::CursorAccount;

    #[test]
    fn no_unverified_subscription_or_browser_metering() {
        let mut owner = CursorAccount {
            personal: true,
            expires_at: Some(100),
            binding: Some(digest(&"local")),
        };
        let allowance = |end| Payment::Included {
            account: "owner".into(),
            expires: end,
            overages_disabled: true,
        };
        let metered = Payment::HardCap {
            account: "owner".into(),
            expires: 90,
            non_reloading: true,
            ceiling_micros: 1,
            calls_per_statement: 1,
        };
        assert!(allow(&owner, &allowance(100)).is_ok());
        assert!(allow(&owner, &allowance(101)).is_err());
        assert!(allow(&owner, &metered).is_err());
        owner.expires_at = None;
        owner.binding = None;
        assert!(allow(&owner, &allowance(90)).is_err());
        owner.personal = false;
        assert!(allow(&owner, &metered).is_ok());
        let record =
            json!({"authorization":null,"models":[],"in_flight":[],"allowance":{"outstanding":{}}});
        assert!(free(&record));
        for field in ["authorization", "models", "in_flight", "allowance"] {
            let mut changed = record.clone();
            changed[field] = json!("pending");
            assert!(!free(&changed));
        }
    }

    // No test consults the system credential store or launches a browser.
    #[tokio::test]
    async fn invalid_or_active_requests_fail_before_any_key_store_access() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("db"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        for action in [
            json!({"action":"login","account":"cursor-home","days":90,"create_sdk_key":false}),
            json!({"action":"login","account":"cursor-home","days":999,"create_sdk_key":true}),
            json!({"action":"renew","account":"cursor-home","days":90,"expires_at":30,"replace_sdk_key":true}),
            json!({"action":"login","account":"codex-included","days":90,"create_sdk_key":true}),
            json!({"action":"forget","account":"cursor-home","expires_at":100,"confirm_local_only":false}),
            json!({"action":"status","account":"../other"}),
        ] {
            assert!(
                rt.cursor_access(serde_json::from_value(action)?)
                    .await
                    .is_err()
            );
            assert!(rt.sign_in.lock().is_none());
        }
        let account = "cursor-home";
        let token = CancellationToken::new();
        *rt.sign_in.lock() = Some(PendingLogin {
            account: account.into(),
            token: token.clone(),
        });
        {
            let _guard = LoginGuard(&rt.sign_in);
            let source = |alias: &str| Source {
                provider: "cursor".into(),
                account: alias.into(),
            };
            assert!(rt.check_sign_in(&source(account)).is_err());
            assert!(rt.check_sign_in(&source("other")).is_ok());
            rt.cancel_login();
            assert!(token.is_cancelled());
            assert!(rt.check_sign_in(&source(account)).is_err());
        }
        assert!(rt.sign_in.lock().is_none());
        db.set_local("account-authorization/cursor-home",&json!({"provider":"cursor",
            "payment":{"kind":"included","account":account,"overages_disabled":true,"expires":now()+3600}}))?;
        assert!(rt.check_cursor_alias(account, true).is_err());
        db.set_local("provider-login/cursor-home", &digest(&"owner"))?;
        rt.check_cursor_alias(account, true)?;
        let mut blocked = rt.account_status(account)?;
        blocked["allowance"]["outstanding"] = json!({"pending":{}});
        assert!(!rt.can_renew_cursor(account, &blocked)?);
        rt.state.lock().settings.contribution.enabled = true;
        assert!(rt.check_cursor_alias(account, true).is_err());
        rt.state.lock().settings.contribution.enabled = false;
        assert!(
            rt.cursor_access(CursorAccess::Renew {
                account: account.into(),
                days: 90,
                expires_at: 30,
                replace_sdk_key: false
            })
            .await
            .is_err()
        );
        assert!(
            rt.cursor_access(CursorAccess::Login {
                account: account.into(),
                days: 90,
                create_sdk_key: true
            })
            .await
            .is_err()
        );
        assert!(
            rt.cursor_access(CursorAccess::Forget {
                account: account.into(),
                expires_at: 10,
                confirm_local_only: true
            })
            .await
            .is_err()
        );
        assert!(rt.sign_in.lock().is_none());
        assert!(
            serde_json::from_value::<CursorAccess>(json!({"action":"login","account":account,
            "days":90,"create_sdk_key":true,"callback":"untrusted"}))
            .is_err()
        );
        Ok(())
    }
}
