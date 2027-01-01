//! Owner-only account administration. These commands never buy credits,
//! update a provider's billing settings or accept a credential in an argument.
use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use kithrail_core::{now, valid_name};
use kithrail_providers::Payment;
use kithrail_store::Allowance;
use serde_json::{Value, json};

#[derive(Args)]
pub struct Window {
    /// Account alias used by the OS credential entry and all models sharing this limit.
    account: String,
    /// Maximum provider invocations, including connection tests, corrections and review.
    #[arg(long)]
    calls: u64,
    /// Local authorization lifetime in hours. This never renews automatically.
    #[arg(long)]
    hours: u32,
    /// Confirmed provider reset time as Unix seconds. Omit if unknown.
    #[arg(long)]
    reset_at: Option<u64>,
    /// Confirmed start of the same provider window as Unix seconds.
    #[arg(long, requires = "reset_at")]
    started_at: Option<u64>,
    #[arg(long, default_value_t = 20)]
    reserve_percent: u8,
    #[arg(long, default_value_t = 5)]
    emergency_percent: u8,
}
impl Window {
    fn limits(&self, cap: u64) -> Result<(Allowance, u64)> {
        let at = now();
        let expires = at + u64::from(self.hours) * 3600;
        ensure!(
            valid_name(&self.account) && self.calls > 0 && self.hours > 0,
            "specify a valid account, positive calls and lifetime"
        );
        ensure!(
            self.started_at.is_none_or(|t| t <= at) && self.reset_at.is_none_or(|t| t > at),
            "provider window is not active"
        );
        ensure!(
            self.emergency_percent <= self.reserve_percent && self.reserve_percent <= 100,
            "emergency reserve must fit the overall reserve"
        );
        let allowance = Allowance {
            capacity: self.calls,
            start: self.started_at.unwrap_or(at),
            reset: self.reset_at,
            reserve_percent: self.reserve_percent,
            emergency_percent: self.emergency_percent,
            estimated: self.started_at.is_none() || self.reset_at.is_none(),
            cap_micros: cap,
            ..Default::default()
        };
        Ok((
            allowance,
            self.reset_at.map_or(expires, |end| end.min(expires)),
        ))
    }
    fn authorize(&self, provider: String, payment: Payment, allowance: Allowance) -> Result<Value> {
        payment.validate(&provider, now())?;
        Ok(
            json!({"op":"authorize_provider","source":{"provider":provider,"account":self.account},"payment":payment,"allowance":allowance}),
        )
    }
}
#[derive(Subcommand)]
pub enum Account {
    /// List compatible models, the catalog fingerprint and account limits without generating text.
    Models {
        #[arg(value_parser=["codex","claude","cursor"])]
        provider: String,
        account: String,
    },
    /// Connect a model or a reviewed catalog for automatic task matching.
    /// Requires an existing account grant and a project that permits the service.
    Assign {
        #[arg(value_parser=["codex","claude","cursor"])]
        provider: String,
        account: String,
        project: String,
        #[arg(long)]
        spec: String,
        /// Exact fingerprint from account models. Also required with --model for included Cursor calls.
        #[arg(long, required_unless_present = "model")]
        catalog: Option<String>,
        #[arg(long, required_unless_present = "catalog")]
        model: Option<String>,
        /// Also allow supported reviewers to receive project screenshots.
        #[arg(long, conflicts_with = "roles")]
        screenshots: bool,
        /// Allow the selected models to use included calls to suggest idle
        /// improvements for this project. Omit to remove this permission.
        #[arg(long, conflicts_with = "roles")]
        discover: bool,
        // Old scripts explicitly constrained what data could be sent.
        #[arg(long="role", hide=true, value_delimiter=',', value_parser=["plan","implement","review","assist","visual"])]
        roles: Vec<String>,
    },
    /// Show local grants, remaining capacity, holds and active calls. Never contacts the provider.
    Show { account: String },
    /// Show the most recent 100 grants and charges. Page with the last record ID.
    History {
        account: String,
        #[arg(long)]
        before: Option<u64>,
    },
    /// Set the shared window for ALL existing assignments on this account.
    /// Review 'account show' first. Chargeable overages must be disabled.
    Included {
        #[arg(value_parser=["codex","claude","cursor"])]
        provider: String,
        #[command(flatten)]
        window: Window,
        /// Confirm that the provider cannot charge extra for these calls.
        #[arg(long)]
        confirm_overages_disabled: bool,
    },
    /// Allow an existing, isolated, provider-enforced prepaid account within an explicit budget.
    Metered {
        #[arg(value_parser=["claude","cursor"])]
        provider: String,
        #[command(flatten)]
        window: Window,
        /// Local maximum for the entire window, in millionths of USD.
        #[arg(long)]
        budget_micros: u64,
        /// Existing hard maximum at the provider for this window, in millionths of USD.
        #[arg(long)]
        provider_ceiling_micros: u64,
        /// Sequential calls under one fully reserved provider ceiling. Reconcile
        /// the final total before starting another group. Uncertain calls stop it.
        #[arg(long, default_value_t=1, value_parser=clap::value_parser!(u16).range(1..=10_000))]
        calls_per_statement: u16,
        /// Confirm the cap is enforced, with no reloads, overdrafts or renewal before expiry.
        #[arg(long)]
        confirm_non_reloading_cap: bool,
    },
    /// Reconcile a reservation using the final provider statement for all held invocations.
    Settle {
        account: String,
        reservation: String,
        #[arg(long,value_parser=clap::value_parser!(u64).range(0..=10_000))]
        units: u64,
        #[arg(long)]
        micros: u64,
        #[arg(long)]
        confirmed: bool,
    },
    /// Stop using this account on the node. Holds, usage and the OS credential remain.
    Withdraw { account: String },
}
impl Account {
    pub fn request(self) -> Result<Value> {
        match self {
            Self::Models { provider, account } => Ok(json!({
                "op":"provider_models", "source":{"provider":provider, "account":account}
            })),
            Self::Assign {
                provider,
                account,
                project,
                spec,
                catalog,
                model,
                roles,
                screenshots,
                discover,
            } => {
                ensure!(
                    kithrail_core::valid_hash(&spec)
                        && catalog.as_deref().is_none_or(kithrail_core::valid_hash),
                    "use the full project specification and catalog fingerprints"
                );
                ensure!(
                    provider == "cursor" || catalog.is_none() || model.is_none(),
                    "only Cursor uses a catalog fingerprint to bind one model to the reviewed account"
                );
                ensure!(
                    model.as_ref().is_none_or(|model| !model.trim().is_empty()),
                    "an empty model cannot select all models"
                );
                Ok(json!({
                    "op":"setup_provider", "project":project,
                    "options": {"source":{"provider":provider, "account":account},
                                "model":model.unwrap_or_default(), "approved_catalog":catalog,
                                "approved_spec":spec, "skills":roles,"screenshots":screenshots,
                                "discover":discover}
                }))
            }
            Self::History { account, before } => {
                Ok(json!({"op":"billing_history","account":account,"before":before}))
            }
            Self::Show { account } => Ok(json!({"op":"account","account":account})),
            Self::Withdraw { account } => Ok(json!({"op":"withdraw","account":account})),
            Self::Included {
                provider,
                window,
                confirm_overages_disabled,
            } => {
                ensure!(
                    confirm_overages_disabled,
                    "confirm the account cannot charge for overages"
                );
                let (limits, expires) = window.limits(0)?;
                window.authorize(
                    provider,
                    Payment::Included {
                        account: window.account.clone(),
                        overages_disabled: true,
                        expires,
                    },
                    limits,
                )
            }
            Self::Metered {
                provider,
                window,
                budget_micros,
                provider_ceiling_micros,
                calls_per_statement,
                confirm_non_reloading_cap,
            } => {
                ensure!(
                    confirm_non_reloading_cap
                        && provider_ceiling_micros > 0
                        && provider_ceiling_micros <= budget_micros,
                    "a confirmed non-reloading provider maximum within the explicit budget is required"
                );
                ensure!(
                    u64::from(calls_per_statement) <= window.calls,
                    "calls per statement exceed the account call limit"
                );
                let (limits, expires) = window.limits(budget_micros)?;
                window.authorize(
                    provider,
                    Payment::HardCap {
                        account: window.account.clone(),
                        non_reloading: true,
                        ceiling_micros: provider_ceiling_micros,
                        calls_per_statement,
                        expires,
                    },
                    limits,
                )
            }
            Self::Settle {
                account,
                reservation,
                units,
                micros,
                confirmed,
            } => {
                ensure!(
                    confirmed,
                    "confirm the final charge with the provider before releasing a hold"
                );
                Ok(
                    json!({"op":"settle","account":account,"reservation":reservation,"actual":{"units":units,"micros":micros}}),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Commands {
        #[command(subcommand)]
        account: Account,
    }

    #[test]
    fn a_multi_call_statement_requires_an_explicit_bound_and_hard_cap() -> Result<()> {
        let command = |args: &[&str]| -> Result<Value> {
            Commands::try_parse_from(
                [
                    "test",
                    "metered",
                    "claude",
                    "sample",
                    "--calls",
                    "5",
                    "--hours",
                    "4",
                    "--budget-micros",
                    "1000",
                    "--provider-ceiling-micros",
                    "900",
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )?
            .account
            .request()
        };
        let confirm = "--confirm-non-reloading-cap";
        assert!(command(&["--calls-per-statement", "3"]).is_err());
        assert!(command(&[confirm, "--calls-per-statement", "6"]).is_err());
        assert!(command(&[confirm, "--calls-per-statement", "0"]).is_err());
        let single = command(&[confirm])?;
        assert!(single["payment"].get("calls_per_statement").is_none());
        let group = command(&[confirm, "--calls-per-statement", "3"])?;
        assert_eq!(group["payment"]["calls_per_statement"], 3);
        assert_eq!(group["payment"]["ceiling_micros"], 900);
        assert_eq!(group["allowance"]["capacity"], 5);
        Ok(())
    }

    #[test]
    fn suggestions_need_an_explicit_assign_flag_and_never_grant_a_budget() -> Result<()> {
        let spec = "b".repeat(64);
        let request = |args: &[&str]| -> Result<Value> {
            Commands::try_parse_from(
                [
                    "test",
                    "assign",
                    "codex",
                    "codex-included",
                    "project",
                    "--spec",
                    &spec,
                    "--model",
                    "fixture",
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )?
            .account
            .request()
        };
        assert_eq!(request(&[])?["options"]["discover"], false);
        let body = request(&["--discover"])?;
        let opts: kithrail_runtime::ProviderSetup =
            serde_json::from_value(body["options"].clone())?;
        assert!(opts.discover && opts.skills.is_empty());
        assert!(
            opts.approved_renewal.is_none() && opts.included_limit == 0 && !opts.overages_disabled
        );
        assert!(request(&["--discover", "--role", "plan"]).is_err());
        Ok(())
    }

    #[test]
    fn chosen_cursor_model_can_pin_the_owner_and_cannot_authorize_spending() -> Result<()> {
        let project = "a".repeat(64);
        let spec = "b".repeat(64);
        let selected = "c".repeat(64);
        let request = |args: &[&str]| -> Result<Value> {
            Commands::try_parse_from(
                [
                    "test",
                    "assign",
                    "cursor",
                    "personal",
                    &project,
                    "--spec",
                    &spec,
                    "--role",
                    "plan,assist",
                ]
                .into_iter()
                .chain(args.iter().copied()),
            )?
            .account
            .request()
        };
        assert!(request(&[]).is_err());
        assert!(request(&["--catalog", "all"]).is_err());
        assert!(request(&["--catalog", &selected, "--model", ""]).is_err());
        let pinned = request(&["--catalog", &selected, "--model", "test"])?;
        assert_eq!(pinned["options"]["approved_catalog"], selected);
        assert_eq!(pinned["options"]["model"], "test");
        for (args, single) in [
            (["--catalog", selected.as_str()], false),
            (["--model", "test"], true),
        ] {
            let body = request(&args)?;
            assert_eq!(body["op"], "setup_provider");
            let opts: kithrail_runtime::ProviderSetup =
                serde_json::from_value(body["options"].clone())?;
            assert_eq!(opts.approved_catalog.is_none(), single);
            assert_eq!(!opts.model.is_empty(), single);
            assert_eq!(opts.included_limit, 0);
            assert!(!opts.overages_disabled);
            assert_eq!(opts.skills.len(), 2);
        }
        Ok(())
    }
}
