//! The browser and daemon own the SDK callback. The renderer receives
//! only credential state and an expiry, never the login URL or SDK key.
use crate::{
    consent::{Prompt, Review, present},
    provider_key::Service,
};
use anyhow::{Result, bail, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum Action {
    Status {
        account: String,
    },
    Login {
        account: String,
        days: u16,
    },
    Renew {
        account: String,
        days: u16,
        expires_at: u64,
    },
    Forget {
        account: String,
        expires_at: u64,
    },
}

impl Action {
    fn account(&self) -> Result<&str> {
        let account = match self {
            Self::Status { account }
            | Self::Login { account, .. }
            | Self::Renew { account, .. }
            | Self::Forget { account, .. } => account,
        };
        Service::Cursor.alias(account)?;
        if let Self::Login { days, .. } | Self::Renew { days, .. } = self {
            ensure!(
                matches!(days, 30 | 90 | 365),
                "Choose a 30, 90 or 365 day key"
            );
        }
        if let Self::Forget { expires_at, .. } | Self::Renew { expires_at, .. } = self {
            ensure!(
                valid_date(&json!(expires_at)),
                "Check the saved login first"
            );
        }
        Ok(account)
    }
    fn review(&self, status: &Value) -> Result<Review> {
        let account = self.account()?;
        ensure!(
            if matches!(self, Self::Renew { .. }) {
                status["renewable"] == true
            } else {
                status["editable"] == true
            },
            "Check your current account status and settle pending calls before changing the login"
        );
        let login = &status["login"];
        let (title, detail, button, request) = match self {
            Self::Login { days, .. } if login["state"] == "missing" => (
                "Sign in with Cursor?",
                format!(
                    "For {account}, the official SDK will open your browser to create a separate Kithrail key for up to {days} days. Check the selected account before approving. The key stays in this computer’s credential store and does not renew automatically.\n\nThis does not use the editor session, authorize work or enable spending. Disable paid overages and automatic purchases with the provider before authorizing subscription work."
                ),
                "Open browser",
                json!({"action":"login","account":account,"days":days,"create_sdk_key":true}),
            ),
            Self::Renew {
                expires_at, days, ..
            } if login["state"] == "browser" && login["expires_at"] == *expires_at => (
                "Renew this Cursor login?",
                format!(
                    "Create a Kithrail key for up to {days} days and replace the key for {account} on this device. Use the same personal account. The key must extend the current expiry. Agents, call history, budgets and existing project access stay unchanged.\n\nRevoke the previous key separately in the provider dashboard."
                ),
                "Renew in browser",
                json!({"action":"renew","account":account,"days":days,"expires_at":expires_at,"replace_sdk_key":true}),
            ),
            Self::Forget { expires_at, .. }
                if login["state"] == "browser" && login["expires_at"] == *expires_at =>
            {
                (
                    "Remove the saved Cursor login?",
                    format!(
                        "Remove the Kithrail SDK key for {account} from this computer only. This cannot revoke it with the provider. Revoke the key separately in the provider dashboard."
                    ),
                    "Remove locally",
                    json!({"action":"forget","account":account,"expires_at":expires_at,"confirm_local_only":true}),
                )
            }
            _ => bail!("Check the current login before changing it"),
        };
        Ok(Review {
            title: title.into(),
            detail,
            button,
            request: json!({"op":"cursor_auth","request":request}),
        })
    }
}

fn valid_date(date: &Value) -> bool {
    date.as_u64()
        .is_some_and(|t| (1..=253_402_300_799).contains(&t))
}

fn project_status(value: &Value) -> Result<Value> {
    ensure!(
        value["editable"].is_boolean(),
        "Check your Cursor connection"
    );
    let raw = &value["login"];
    let login = match raw["state"].as_str() {
        Some(state @ ("missing" | "manual")) => json!({"state":state}),
        Some("browser") if raw["expired"].is_boolean() && valid_date(&raw["expires_at"]) => {
            json!({"state":"browser","expires_at":raw["expires_at"],"expired":raw["expired"]})
        }
        _ => bail!("Check your Cursor connection"),
    };
    let mut status = json!({"login":login,"editable":value["editable"]});
    if status["login"]["state"] == "browser"
        && status["editable"] == false
        && value["renewable"] == true
    {
        status["renewable"] = json!(true);
    }
    Ok(status)
}

async fn exchange(request: Value) -> Result<Value> {
    let reply = tokio::task::spawn_blocking(move || rpc(&home(), &request)).await;
    match reply {
        Ok(Ok(value)) => project_status(&value),
        _ => bail!(
            "Check the daemon, installed Cursor adapter and credential store. If a browser login was approved, revoke any unused Kithrail key in the provider dashboard."
        ),
    }
}

async fn execute(window: &tauri::WebviewWindow, action: Action) -> Result<Option<Value>> {
    let account = action.account()?;
    let _prompt = Prompt::claim()?;
    let status =
        exchange(json!({"op":"cursor_auth","request":{"action":"status","account":account}}))
            .await?;
    if matches!(action, Action::Status { .. }) {
        return Ok(Some(status));
    }
    let review = action.review(&status)?;
    let Some(approved) = present(window, review).await.map_err(anyhow::Error::msg)? else {
        return Ok(None);
    };
    Ok(Some(exchange(approved).await?))
}

#[tauri::command]
pub async fn cursor_login(
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<Option<Value>, String> {
    execute(&window, action).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_consent_is_scoped_and_required() -> Result<()> {
        let create = Action::Login {
            account: "studio".into(),
            days: 365,
        };
        let remove = Action::Forget {
            account: "studio".into(),
            expires_at: 17,
        };
        let free = json!({"editable":true,"login":{"state":"missing"}});
        let browser = json!({"editable":true,"login":{"state":"browser","expires_at":17}});
        let prompt = create.review(&free)?;
        assert!(prompt.detail.contains("365") && prompt.detail.contains("studio"));
        assert_eq!(prompt.request["request"]["create_sdk_key"], true);
        assert!(create.review(&browser).is_err());
        let renew = Action::Renew {
            account: "studio".into(),
            days: 90,
            expires_at: 17,
        };
        assert!(renew.review(&browser).is_err());
        let enrolled = project_status(
            &json!({"editable":false,"renewable":true,"login":{"state":"browser","expires_at":17,"expired":true}}),
        )?;
        assert_eq!(
            renew.review(&enrolled)?.request["request"]["replace_sdk_key"],
            true
        );
        assert!(remove.review(&enrolled).is_err());
        assert!(
            renew
                .review(&json!({"renewable":true,"login":{"state":"browser","expires_at":18}}))
                .is_err()
        );
        assert!(remove.review(&free).is_err());
        assert!(
            remove
                .review(&json!({"editable":false,"login":browser["login"]}))
                .is_err()
        );
        assert!(
            remove
                .review(&json!({"editable":true,"login":{"state":"browser","expires_at":18}}))
                .is_err()
        );
        assert_eq!(
            remove.review(&browser)?.request["request"]["confirm_local_only"],
            true
        );
        for (alias, days) in [
            ("../tom", 30),
            ("codex-included", 90),
            ("claude-included", 365),
            ("studio", 0),
            ("studio", 366),
        ] {
            assert!(
                Action::Login {
                    account: alias.into(),
                    days
                }
                .review(&free)
                .is_err()
            );
        }
        for field in [
            "create_sdk_key",
            "replace_sdk_key",
            "key",
            "url",
            "confirm_local_only",
        ] {
            let mut action = json!({"action":"login","account":"studio","days":30});
            action[field] = json!(true);
            assert!(serde_json::from_value::<Action>(action).is_err());
        }
        Ok(())
    }

    #[test]
    fn projection_discards_unrecognized_provider_data() -> Result<()> {
        let mut reply = json!({"editable":true,"key":"private","login":{"state":"browser","expires_at":21,"expired":true,"url":"private"}});
        assert_eq!(
            project_status(&reply)?,
            json!({"editable":true,"login":{"state":"browser","expires_at":21,"expired":true}})
        );
        for key in ["state", "expires_at", "expired"] {
            let mut invalid = reply.clone();
            invalid["login"][key] = json!("private");
            assert!(project_status(&invalid).is_err());
        }
        reply["login"]["state"] = json!("manual");
        assert_eq!(
            project_status(&reply)?,
            json!({"editable":true,"login":{"state":"manual"}})
        );
        Ok(())
    }
}
