//! The renderer can request a review. Only a second, native owner action
//! can authorize a new metered account or settle a particular reservation.
use super::{
    consent::{Prompt, Review, present},
    provider_key::Service,
};
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Authorize {
        service: Service,
        account: String,
        calls: u16,
        hours: u16,
        calls_per_statement: u16,
        budget_micros: u64,
        ceiling_micros: u64,
        confirmed: bool,
    },
    Settle {
        account: String,
        reservation: String,
        units: u16,
        micros: u64,
        confirmed: bool,
    },
}

fn price(micros: u64) -> String {
    format!("USD {}.{:06}", micros / 1_000_000, micros % 1_000_000)
}

impl Change {
    fn prepare(self, at: u64, read: impl FnOnce(&str) -> Result<Value>) -> Result<Review> {
        match self {
            Self::Authorize {
                service,
                account,
                calls,
                hours,
                calls_per_statement,
                budget_micros,
                ceiling_micros,
                confirmed,
            } => {
                service.alias(&account)?;
                ensure!(
                    confirmed
                        && (1..=10_000).contains(&calls)
                        && (1..=168).contains(&hours)
                        && (1..=calls).contains(&calls_per_statement)
                        && ceiling_micros > 0
                        && ceiling_micros <= budget_micros
                        && budget_micros <= 9_007_199_254_740_991,
                    "Check confirmed account limits, amounts and duration"
                );
                let expires = at
                    .checked_add(u64::from(hours) * 3600)
                    .context("Invalid account lifetime")?;
                let provider = service.title().to_ascii_lowercase();
                let ceiling = price(ceiling_micros);
                let budget = price(budget_micros);
                Ok(Review {
                    title: format!("Authorize paid {} usage for {account}?", service.title()),
                    detail: format!(
                        "Provider maximum {ceiling}\nLocal budget {budget}\n{calls} calls in {hours} hours, up to {calls_per_statement} sequential calls per statement. All projects and models on this account share these limits.\n\nConfirm the provider already enforces the maximum without overdrafts, reloads or an earlier reset. Kithrail cannot verify or set it. This grant does not assign models."
                    ),
                    button: "Authorize paid usage",
                    request: json!({"op":"authorize_provider","unused_only":true,
                        "source":{"provider":provider,"account":account},
                        "payment":{"kind":"hard_cap","account":account,"non_reloading":true,
                            "ceiling_micros":ceiling_micros,"expires":expires,"calls_per_statement":calls_per_statement},
                        "allowance":{"capacity":calls,"cap_micros":budget_micros,"start":at,"reset":expires,"estimated":true}}),
                })
            }
            Self::Settle {
                account,
                reservation,
                units,
                micros,
                confirmed,
            } => {
                ensure!(
                    confirmed
                        && !account.is_empty()
                        && account.len() <= 64
                        && account
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                        && reservation.len() == 32
                        && reservation.bytes().all(|b| b.is_ascii_hexdigit())
                        && micros <= 9_007_199_254_740_991,
                    "Check the account and confirmed statement"
                );
                let snapshot = read(&account)?;
                let active = snapshot["in_flight"]
                    .as_array()
                    .context("Cannot verify active reservations")?;
                let ledger = &snapshot["allowance"];
                let hold = &ledger["outstanding"][&reservation];
                ensure!(
                    !active.iter().any(|id| id == &reservation)
                        && hold["units"]
                            .as_u64()
                            .is_some_and(|n| n >= u64::from(units))
                        && hold["micros"].as_u64().is_some_and(|n| n >= micros)
                        && ledger["batch"]["completed"].as_u64().unwrap_or(0) <= u64::from(units),
                    "Reservation changed or in use. Refresh account history and verify the final totals"
                );
                Ok(Review {
                    title: format!("Confirm final usage for {account}?"),
                    detail: format!(
                        "Reservation {reservation}\n{units} calls charged in total · {}\n\nUse only a final provider statement. This records the charge and releases the remaining hold. Eligible work may resume immediately under the existing grant.",
                        price(micros)
                    ),
                    button: "Record final usage",
                    request: json!({"op":"settle","account":account,"reservation":reservation,
                        "actual":{"units":units,"micros":micros}}),
                })
            }
        }
    }
}

#[tauri::command]
pub async fn review_account(window: tauri::WebviewWindow, change: Change) -> Result<bool, String> {
    if super::verifying() || window.label() != "main" {
        return Err("Account review unavailable".into());
    }
    let _prompt = Prompt::claim().map_err(|e| e.to_string())?;
    let started = Instant::now();
    let review = tokio::task::spawn_blocking(move || -> Result<Review> {
        let at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        change.prepare(at, |account| {
            rpc(&home(), &json!({"op":"account","account":account}))
        })
    })
    .await
    .map_err(|_| "Could not prepare account review")?
    .map_err(|e| e.to_string())?;
    let Some(request) = present(&window, review).await? else {
        return Ok(false);
    };
    if started.elapsed() > Duration::from_secs(300) {
        return Err("Review expired. Check the current allowance and try again.".into());
    }
    tokio::task::spawn_blocking(move || {
        rpc(&home(), &request)
            .map(|_| true)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Account update interrupted. Check account history before trying again.")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_confirmation_cannot_buy_credits_or_overwrite_an_account() -> Result<()> {
        let form = json!({"operation":"authorize","service":"claude","account":"team","calls":8,"hours":6,
            "calls_per_statement":4,"budget_micros":1_000_001,"ceiling_micros":900_000,"confirmed":true});
        let prepare = |value: Value| -> Result<Review> {
            serde_json::from_value::<Change>(value)?.prepare(80, |_| unreachable!())
        };
        let review = prepare(form.clone())?;
        assert!(review.detail.contains("USD 0.900000") && review.detail.contains("USD 1.000001"));
        assert_eq!(review.request["unused_only"], true);
        assert_eq!(review.request["payment"]["expires"], 21680);
        assert_eq!(review.request["payment"]["calls_per_statement"], 4);
        for (field, bad) in [
            ("confirmed", json!(false)),
            ("account", json!("a/b")),
            ("hours", json!(169)),
            ("ceiling_micros", json!(1_000_002)),
            ("service", json!("codex")),
            ("calls_per_statement", json!(9)),
            ("budget_micros", json!(0)),
            ("unused_only", json!(false)),
        ] {
            let mut changed = form.clone();
            changed[field] = bad;
            assert!(prepare(changed).is_err());
        }
        Ok(())
    }

    #[test]
    fn final_usage_requires_a_current_idle_reservation_and_a_confirmed_total() -> Result<()> {
        let id = "a".repeat(32);
        let check = |active: bool, units: u16, micros: u64, confirmed: bool| {
            Change::Settle{
            account:"sample".into(),reservation:id.clone(),units,micros,confirmed
        }.prepare(10,|_| Ok(json!({"in_flight":if active{vec![&id]}else{vec![]},
            "allowance":{"batch":{"completed":2},"outstanding":{(id.clone()):{"units":3,"micros":40}}}})))
        };
        assert!(check(true, 3, 30, true).is_err());
        assert!(check(false, 2, 41, true).is_err());
        assert!(check(false, 3, 40, false).is_err());
        assert!(check(false, 1, 10, true).is_err());
        let review = check(false, 3, 40, true)?;
        assert_eq!(review.request["actual"], json!({"units":3,"micros":40}));
        Ok(())
    }
}
