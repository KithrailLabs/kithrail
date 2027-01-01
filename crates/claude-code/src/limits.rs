//! Only closed operational fields may leave the owner-local CLI. The stream
//! can omit utilization or a reset, and it is not a billing guarantee.
#[cfg(any(unix, test))]
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
#[cfg(any(unix, test))]
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitScope {
    Account,
    FiveHour,
    SevenDay,
    SevenDayOpus,
    SevenDaySonnet,
}

impl LimitScope {
    pub fn minutes(self) -> Option<u64> {
        match self {
            Self::Account => None,
            Self::FiveHour => Some(300),
            Self::SevenDay | Self::SevenDayOpus | Self::SevenDaySonnet => Some(10080),
        }
    }

    pub fn applies_to(self, model: &str) -> bool {
        match self {
            Self::SevenDayOpus => model.starts_with("claude-opus-"),
            Self::SevenDaySonnet => model.starts_with("claude-sonnet-"),
            _ => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitState {
    Allowed,
    Warning,
    Rejected,
    Overage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateSignal {
    pub scope: LimitScope,
    pub state: LimitState,
    pub used: Option<u8>,
    pub resets_at: Option<u64>,
}

impl RateSignal {
    pub fn denied(self) -> bool {
        matches!(self.state, LimitState::Rejected | LimitState::Overage)
    }

    #[cfg(any(unix, test))]
    pub(crate) fn from_info(info: &Value) -> Result<Self> {
        let active = info["isUsingOverage"].as_bool();
        let kind = info["rateLimitType"].as_str();
        let overage = active == Some(true) || kind == Some("overage");
        let state = if overage {
            LimitState::Overage
        } else {
            match info["status"].as_str() {
                Some("allowed") => LimitState::Allowed,
                Some("allowed_warning") => LimitState::Warning,
                Some("rejected") => LimitState::Rejected,
                _ => bail!("unknown Claude Code quota status"),
            }
        };
        let denied = matches!(state, LimitState::Rejected | LimitState::Overage);
        ensure!(
            denied || active.is_some() || info["isUsingOverage"].is_null(),
            "invalid Claude Code overage signal"
        );
        let scope = if overage || (!info["isUsingOverage"].is_null() && active.is_none()) {
            LimitScope::Account
        } else {
            match kind {
                Some("five_hour") => LimitScope::FiveHour,
                Some("seven_day") => LimitScope::SevenDay,
                Some("seven_day_opus") => LimitScope::SevenDayOpus,
                Some("seven_day_sonnet") => LimitScope::SevenDaySonnet,
                _ => LimitScope::Account,
            }
        };
        // A malformed optional hint must never discard a definite denial.
        let used = info["utilization"]
            .as_f64()
            .filter(|value| (0.0..=1.0).contains(value))
            .and_then(|value| (0..=100u8).find(|n| value <= f64::from(*n) / 100.0));
        let resets_at = info["resetsAt"]
            .as_u64()
            .filter(|n| (1..=253_402_300_799).contains(n));
        ensure!(
            denied || used.is_some() || info["utilization"].is_null(),
            "invalid Claude Code utilization"
        );
        ensure!(
            denied || resets_at.is_some() || info["resetsAt"].is_null(),
            "invalid Claude Code quota time"
        );
        Ok(Self {
            scope,
            state,
            used,
            resets_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn optional_signals_retain_only_operational_fields() -> Result<()> {
        let parse = RateSignal::from_info;
        let report = parse(
            &json!({"status":"allowed_warning","rateLimitType":"seven_day_opus",
            "resetsAt":2_000_000_000_u64,"utilization":0.7901,"private":"hidden","overageDisabledReason":"secret"}),
        )?;
        assert_eq!(
            serde_json::to_value(report)?,
            json!({"scope":"seven_day_opus","state":"warning",
            "used":80,"resets_at":2_000_000_000_u64})
        );
        assert!(report.scope.applies_to("claude-opus-5"));
        assert!(!report.scope.applies_to("claude-sonnet-5"));
        assert_eq!(report.scope.minutes(), Some(10080));
        for (u, n) in [
            (0.0, 0),
            (0.07, 7),
            (0.29, 29),
            (0.7, 70),
            (0.9999, 100),
            (1.0, 100),
        ] {
            assert_eq!(
                parse(&json!({"status":"allowed","utilization":u}))?.used,
                Some(n)
            );
        }
        assert!(parse(&json!({"status":"rejected"}))?.denied());
        let rejected = parse(
            &json!({"status":"rejected","resetsAt":-1,"utilization":"oops","isUsingOverage":"false"}),
        )?;
        assert!(rejected.denied());
        assert_eq!(
            (rejected.scope, rejected.used, rejected.resets_at),
            (LimitScope::Account, None, None)
        );
        for info in [
            json!({"status":"allowed","rateLimitType":"overage"}),
            json!({"status":"allowed","rateLimitType":"seven_day_opus","isUsingOverage":true}),
        ] {
            let report = parse(&info)?;
            assert!(report.denied());
            assert_eq!(report.scope, LimitScope::Account);
        }
        Ok(())
    }

    #[test]
    fn malformed_signals_cannot_report_more_available_usage() {
        for info in [
            json!(null),
            json!({"status":"ok"}),
            json!({"status":"allowed","resetsAt":-1}),
            json!({"status":"allowed","utilization":"0"}),
            json!({"status":"allowed","utilization":1.1}),
            json!({"status":"allowed","utilization":-0.1}),
            json!({"status":"allowed","isUsingOverage":"false"}),
        ] {
            assert!(RateSignal::from_info(&info).is_err());
        }
    }
}
