//! Owner-only browser login via the local node. The SDK receives no model,
//! project or payment permission. No login URL or credential enters the CLI.
use anyhow::{Result, ensure};
use clap::Subcommand;
use kithrail_runtime::CursorAccess;
use serde_json::{Value, json};

#[derive(Subcommand)]
pub(super) enum Action {
    /// Inspect this device's local SDK key type and expiry. Does not contact Cursor.
    Status { account: String },
    /// Open Cursor's official website to create a separate expiring user key.
    Login {
        account: String,
        /// Key lifetime in days. A new explicit login is required at expiry.
        #[arg(long,default_value="90",value_parser=["30","90","365"])]
        days: String,
        /// Confirm creating a Kithrail API key and saving it to the OS credential store.
        #[arg(long)]
        create_sdk_key: bool,
    },
    /// Renew an enrolled browser key for the same user while contributions are paused.
    Renew {
        account: String,
        /// Current local key expiry from cursor-auth status.
        #[arg(long)]
        expires_at: u64,
        #[arg(long,default_value="90",value_parser=["30","90","365"])]
        days: String,
        /// Replace this local key only. Revoke the superseded key in the provider dashboard.
        #[arg(long)]
        replace_sdk_key: bool,
    },
    /// Forget a browser key after withdrawal. Revoke it separately in the provider dashboard.
    Forget {
        account: String,
        #[arg(long)]
        expires_at: u64,
        #[arg(long)]
        confirm_local_only: bool,
    },
    /// Cancel the currently pending provider login on this device.
    Cancel,
}

impl Action {
    pub(super) fn request(self) -> Result<Value> {
        let request = match self {
            Self::Status { account } => CursorAccess::Status { account },
            Self::Login {
                account,
                days,
                create_sdk_key,
            } => {
                ensure!(
                    create_sdk_key,
                    "use --create-sdk-key only if you authorize creating an expiring personal SDK key. No work or purchases are authorized"
                );
                CursorAccess::Login {
                    account,
                    days: days.parse()?,
                    create_sdk_key,
                }
            }
            Self::Renew {
                account,
                expires_at,
                days,
                replace_sdk_key,
            } => {
                ensure!(
                    replace_sdk_key && expires_at > 0,
                    "use --replace-sdk-key with the current login expiry to renew the same account. Revoke the old key in the provider dashboard"
                );
                CursorAccess::Renew {
                    account,
                    expires_at,
                    days: days.parse()?,
                    replace_sdk_key,
                }
            }
            Self::Forget {
                account,
                expires_at,
                confirm_local_only,
            } => {
                ensure!(
                    confirm_local_only,
                    "use --confirm-local-only to remove the saved key. Revoke it separately with the provider"
                );
                CursorAccess::Forget {
                    account,
                    expires_at,
                    confirm_local_only,
                }
            }
            Self::Cancel => return Ok(json!({"op":"cancel_login"})),
        };
        Ok(json!({"op":"cursor_auth","request":request}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use kithrail_runtime::Control;

    #[derive(Parser)]
    struct Input {
        #[command(subcommand)]
        action: Action,
    }

    #[test]
    fn login_and_removal_require_explicit_consent() -> Result<()> {
        let parse = |args: &[&str]| -> Result<Value> {
            Input::try_parse_from(["test"].into_iter().chain(args.iter().copied()))?
                .action
                .request()
        };
        for invalid in [
            vec!["login", "owner"],
            vec!["login", "owner", "--days", "80", "--create-sdk-key"],
            vec!["login", "owner", "--create-sdk-key", "--allow-paid"],
            vec!["renew", "owner", "--expires-at", "456"],
            vec!["renew", "owner", "--expires-at", "0", "--replace-sdk-key"],
            vec!["forget", "owner", "--expires-at", "456"],
        ] {
            assert!(parse(&invalid).is_err());
        }
        for valid in [
            vec!["status", "owner"],
            vec!["cancel"],
            vec!["login", "owner", "--create-sdk-key"],
            vec!["login", "owner", "--create-sdk-key", "--days", "365"],
            vec!["renew", "owner", "--expires-at", "456", "--replace-sdk-key"],
            vec![
                "forget",
                "owner",
                "--expires-at",
                "456",
                "--confirm-local-only",
            ],
        ] {
            serde_json::from_value::<Control>(parse(&valid)?)?;
        }
        Ok(())
    }
}
