//! Device-wide owner budgets in the encrypted local database. A running
//! compute interval is prepaid at the owner's conservative wall-power bound.
//! The peer payload limit covers every project and connection together.
use super::*;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const KEY: &str = "owner/physical-budgets/v1";
const DAY: u64 = 86400;
const SLICE: u64 = 15;
const STOP_MARGIN: u64 = 3;
const MIB: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnergyPlan {
    /// A user-supplied upper bound for the entire machine at the wall.
    pub watts: u32,
    pub daily_wh: u32,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhysicalLimits {
    pub power: Option<EnergyPlan>,
    pub peer_mib_per_minute: Option<u32>,
}

impl PhysicalLimits {
    fn check(&self) -> Result<()> {
        if let Some(p) = self.power {
            ensure!(
                (1..=100_000).contains(&p.watts)
                    && (1..=10_000_000).contains(&p.daily_wh)
                    && u64::from(p.daily_wh) * 3600 >= u64::from(p.watts) * SLICE,
                "enter a power bound of 1 to 100000 watts and a daily allowance covering at least 15 seconds"
            );
        }
        ensure!(
            self.peer_mib_per_minute
                .is_none_or(|m| (1..=1_048_576).contains(&m)),
            "enter a transfer allowance of 1 to 1048576 MiB per minute"
        );
        Ok(())
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counters {
    limits: PhysicalLimits,
    revision: u64,
    day: u64,
    charged_ws: u64,
    // One bucket per UTC second. Keep the oldest partial second as well.
    window: BTreeMap<u64, u64>,
}

#[derive(Clone)]
struct PaidInterval {
    wall_end: u64,
    monotonic_end: Instant,
}

#[derive(Default, Clone)]
pub(super) struct Meter {
    counters: Counters,
    paid: Option<PaidInterval>,
}

impl Counters {
    fn expected(&self) -> Id {
        digest(&("physical-limits/v1", self.revision, self.limits))
    }
    fn recent(&self, at: u64) -> u64 {
        self.window
            .range(at.saturating_sub(60)..)
            .fold(0u64, |total, (_, n)| total.saturating_add(*n))
    }
    fn payload_clock_hold(&self, at: u64) -> bool {
        self.limits.peer_mib_per_minute.is_some()
            && self.window.last_key_value().is_some_and(|(t, _)| *t > at)
    }
    fn remaining_ws(&self, at: u64) -> Option<u64> {
        let plan = self.limits.power?;
        let charged = if at / DAY > self.day {
            0
        } else {
            self.charged_ws
        };
        Some((u64::from(plan.daily_wh) * 3600).saturating_sub(charged))
    }
    fn debit(&mut self, at: u64, bytes: u64) -> bool {
        let Some(mib) = self.limits.peer_mib_per_minute else {
            return true;
        };
        let limit = u64::from(mib) * MIB;
        if bytes > limit || self.payload_clock_hold(at) || self.recent(at) > limit - bytes {
            return false;
        }
        self.window.retain(|t, _| *t >= at.saturating_sub(60));
        *self.window.entry(at).or_default() += bytes;
        true
    }
}

impl Meter {
    /// Every concurrent job shares one whole-machine debit. Extend only
    /// after durably reserving another interval. Never refund unknown usage.
    fn prepay(&mut self, at: u64, instant: Instant) -> Result<bool> {
        let Some(power) = self.counters.limits.power else {
            return Ok(false);
        };
        let day = at / DAY;
        ensure!(
            day >= self.counters.day,
            "device clock moved before the energy window"
        );
        if day != self.counters.day {
            self.counters.day = day;
            self.counters.charged_ws = 0;
            self.paid = None;
        }
        let prepaid = self.paid.as_ref().map_or(0, |p| {
            p.wall_end
                .saturating_sub(at)
                .min(p.monotonic_end.saturating_duration_since(instant).as_secs())
        });
        if prepaid > STOP_MARGIN {
            return Ok(false);
        }
        let watts = u64::from(power.watts);
        let remaining = self.counters.remaining_ws(at).unwrap() / watts;
        let seconds = SLICE
            .min(remaining)
            .min((DAY - at % DAY).saturating_sub(prepaid));
        ensure!(
            prepaid + seconds > STOP_MARGIN,
            "daily electricity allowance exhausted. Work will resume in the next UTC day"
        );
        self.counters.charged_ws += watts * seconds;
        self.paid = Some(PaidInterval {
            wall_end: at + prepaid + seconds,
            monotonic_end: instant + Duration::from_secs(prepaid + seconds),
        });
        Ok(true)
    }
    fn status(&self, at: u64) -> serde_json::Value {
        let counters = &self.counters;
        let recent = counters.recent(at);
        let remaining = counters.remaining_ws(at);
        let payload_hold = counters.payload_clock_hold(at);
        let power_hold = counters.limits.power.is_some() && at / DAY < counters.day;
        let budget_day = if power_hold { counters.day } else { at / DAY };
        let reset = budget_day.saturating_add(1).saturating_mul(DAY);
        let payload_remaining = counters.limits.peer_mib_per_minute.map(|m| {
            if payload_hold {
                0
            } else {
                (u64::from(m) * MIB).saturating_sub(recent)
            }
        });
        serde_json::json!({
            "limits":counters.limits,"expected":counters.expected(),
            "can_compute":self.clone().prepay(at,Instant::now()).is_ok(),
            "power_clock_hold":power_hold,
            "charged_ws":if counters.day==at/DAY || power_hold {counters.charged_ws}else{0},
            "remaining_ws":remaining,"reset":reset,
            "payload_clock_hold":payload_hold,
            "payload_bytes":recent,
            "payload_remaining":payload_remaining,
            "prepaid_until":self.paid.as_ref().filter(|p|p.wall_end>at && p.monotonic_end>Instant::now()).map(|p|p.wall_end),
        })
    }
}

impl Store {
    fn meter(&self) -> Result<MutexGuard<'_, Meter>> {
        self.meter
            .lock()
            .map_err(|_| anyhow::anyhow!("private resource ledger unavailable"))
    }
    pub(super) fn load_meter(&self) -> Result<()> {
        let counters: Counters = self.local(KEY)?.unwrap_or_default();
        counters.limits.check()?;
        ensure!(counters.window.len() <= 61, "invalid transfer window");
        self.meter()?.counters = counters;
        Ok(())
    }
    pub fn physical_limits(&self) -> Result<serde_json::Value> {
        Ok(self.meter()?.status(now()))
    }

    pub fn configure_physical_limits(
        &self,
        expected: &str,
        limits: PhysicalLimits,
    ) -> Result<serde_json::Value> {
        limits.check()?;
        let mut state = self.meter()?;
        ensure!(
            state.counters.expected() == expected,
            "physical limits changed. Inspect them again"
        );
        let mut next = state.clone();
        next.counters.revision = next
            .counters
            .revision
            .checked_add(1)
            .context("limits revision exhausted")?;
        if next.counters.limits.power != limits.power {
            next.paid = None;
        }
        next.counters.limits = limits;
        self.set_local(KEY, &next.counters)?;
        *state = next;
        Ok(state.status(now()))
    }

    pub fn prepay_compute(&self) -> Result<()> {
        let mut state = self.meter()?;
        if state.counters.limits.power.is_none() {
            return Ok(());
        }
        let mut next = state.clone();
        if next.prepay(now(), Instant::now())? {
            self.set_local(KEY, &next.counters)?;
            *state = next;
        }
        Ok(())
    }
    pub fn compute_available(&self) -> Result<bool> {
        let state = self.meter()?;
        if state.counters.limits.power.is_none() {
            return Ok(true);
        }
        Ok(state.clone().prepay(now(), Instant::now()).is_ok())
    }

    /// Admission is bounded before sending control records and before either
    /// endpoint starts an artifact stream. A failed transfer remains charged.
    pub fn reserve_peer_payload(&self, bytes: u64) -> Result<bool> {
        let mut state = self.meter()?;
        if bytes == 0 || state.counters.limits.peer_mib_per_minute.is_none() {
            return Ok(true);
        }
        let mut next = state.counters.clone();
        if !next.debit(now(), bytes) {
            return Ok(false);
        }
        self.set_local(KEY, &next)?;
        state.counters = next;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_reservations_share_one_meter_and_stop_before_overrun() -> Result<()> {
        let mut meter = Meter::default();
        meter.counters.limits.power = Some(EnergyPlan {
            watts: 120,
            daily_wh: 1,
        });
        let start = Instant::now();
        let at = 30 * DAY;
        for tick in 0..27 {
            for _ in 0..10 {
                let _ = meter.prepay(at + tick, start + Duration::from_secs(tick))?;
            }
        }
        assert_eq!(meter.counters.charged_ws, 3600);
        assert!(
            meter
                .prepay(at + 27, start + Duration::from_secs(27))
                .is_err()
        );
        assert!(
            meter
                .prepay(at - 1, start + Duration::from_secs(27))
                .is_err()
        );
        assert!(meter.prepay(at + DAY, start + Duration::from_secs(DAY))?);
        assert_eq!(meter.counters.charged_ws, 1800);
        Ok(())
    }

    #[test]
    fn rolled_back_budgets_explain_a_clock_hold_without_refunding_reservations() -> Result<()> {
        let mut meter = Meter::default();
        meter.counters.limits.power = Some(EnergyPlan {
            watts: 120,
            daily_wh: 1,
        });
        meter.counters.limits.peer_mib_per_minute = Some(2);
        let at = DAY * 19;
        assert!(meter.prepay(at, Instant::now())?);
        assert!(meter.counters.debit(at + 4, MIB));
        let before = meter.status(at - 1);
        assert_eq!(before["power_clock_hold"], true);
        assert_eq!(before["payload_clock_hold"], true);
        assert_eq!(before["charged_ws"], 1800);
        assert_eq!(before["can_compute"], false);
        assert_eq!(before["reset"], at + DAY);
        assert_eq!(before["payload_remaining"], 0);
        let day = meter.status(at);
        assert_eq!(day["power_clock_hold"], false);
        assert_eq!(day["can_compute"], true);
        assert_eq!(day["payload_clock_hold"], true);
        let corrected = meter.status(at + 4);
        assert_eq!(corrected["payload_clock_hold"], false);
        assert_eq!(corrected["payload_remaining"], MIB);
        meter.counters.limits = PhysicalLimits::default();
        let disabled = meter.status(at - 1);
        assert_eq!(disabled["payload_clock_hold"], false);
        assert_eq!(disabled["power_clock_hold"], false);
        assert!(disabled["payload_remaining"].is_null());
        Ok(())
    }

    #[test]
    fn rolling_payload_budget_rejects_clock_rollback_and_oversize() {
        let mut window = Counters::default();
        window.limits.peer_mib_per_minute = Some(1);
        assert!(window.debit(100, MIB / 2));
        assert!(window.debit(101, MIB / 2));
        assert!(!window.debit(100, 1));
        assert!(!window.debit(160, 1));
        assert!(window.debit(161, MIB / 2));
        assert!(!window.debit(162, u64::MAX));
        assert_eq!(window.recent(162), MIB / 2);
    }

    #[test]
    fn editing_limits_restarting_or_racing_requests_cannot_recover_consumed_capacity() -> Result<()>
    {
        let home = tempfile::tempdir()?;
        let path = home.path().join("private");
        let who = Identity::generate();
        let db = Store::open(&path, who.clone())?;
        let first = db.physical_limits()?;
        let limits = PhysicalLimits {
            power: Some(EnergyPlan {
                watts: 240,
                daily_wh: 1,
            }),
            peer_mib_per_minute: Some(1),
        };
        let expected = first["expected"].as_str().unwrap();
        let next = db.configure_physical_limits(expected, limits)?;
        assert!(db.configure_physical_limits(expected, limits).is_err());
        let requests = (0..16)
            .map(|_| {
                let node = db.clone();
                std::thread::spawn(move || node.reserve_peer_payload(MIB / 4).unwrap())
            })
            .collect::<Vec<_>>();
        let count = requests
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|b| *b)
            .count();
        assert_eq!(count, 4);
        db.prepay_compute()?;
        db.prepay_compute()?;
        let paused = db.configure_physical_limits(
            next["expected"].as_str().unwrap(),
            PhysicalLimits::default(),
        )?;
        db.configure_physical_limits(paused["expected"].as_str().unwrap(), limits)?;
        assert!(db.prepay_compute().is_err());
        drop(db);
        let reopened = Store::open(&path, who)?;
        assert_eq!(reopened.physical_limits()?["remaining_ws"], 0);
        assert!(reopened.prepay_compute().is_err());
        assert!(!reopened.reserve_peer_payload(1)?);
        Ok(())
    }
}
