//! User limits on this computer apply to ordinary and scheduled work alike.
use super::*;
use std::time::{Instant, SystemTime};

pub(super) const SENSOR_TIMEOUT: Duration = Duration::from_millis(700);
const READING_TTL: Duration = Duration::from_secs(8);
pub(super) const WAITING_FOR_READING: &str = "Waiting for a fresh system reading";

/// Wall time advances across sleep on platforms where Instant pauses.
/// Instant also catches a stuck or corrected wall clock. Neither time is
/// persisted, and neither alone can extend the other clock's deadline.
#[derive(Clone, Copy)]
pub(super) struct SampleTime {
    wall: SystemTime,
    active: Instant,
}

impl SampleTime {
    pub(super) fn capture() -> Self {
        Self {
            wall: SystemTime::now(),
            active: Instant::now(),
        }
    }

    fn within(self, end: Self, limit: Duration) -> bool {
        end.wall.duration_since(self.wall).is_ok_and(|d| d < limit)
            && end
                .active
                .checked_duration_since(self.active)
                .is_some_and(|d| d < limit)
    }

    pub(super) fn timely(self) -> bool {
        self.within(Self::capture(), SENSOR_TIMEOUT)
    }
}

impl Inner {
    pub(super) fn fresh_reading(&self, at: u64) -> bool {
        // The initial pending reading never permits work. A running
        // monitor timestamps every delivery, including unavailable samples.
        if self.health.total_mib == 0 && self.health.free_mib == 0 {
            return false;
        }
        match self.sample_time {
            Some(start) => {
                self.sampled_at <= at
                    && at - self.sampled_at <= READING_TTL.as_secs()
                    && start.within(SampleTime::capture(), READING_TTL)
            }
            // Fixed test fixtures can supply a constant Health directly.
            // A daemon always needs an actual bounded sensor delivery.
            None => cfg!(test) && self.sampled_at == 0,
        }
    }
}

impl Runtime {
    pub(super) fn enforce_energy(&self, state: &mut Inner) {
        let occupied =
            state.installation.is_some() || state.jobs.values().any(|j| !j.token.is_cancelled());
        if occupied && self.db.prepay_compute().is_err() {
            for job in state.jobs.values() {
                job.token.cancel();
            }
            state.interrupt_setup("Compute paused. Check Device budgets in Control center");
            self.wake.notify_one();
        }
    }

    pub(super) fn physical_limits(
        &self,
        expected: Option<&str>,
        limits: Option<kithrail_store::PhysicalLimits>,
    ) -> Result<Value> {
        match (expected, limits) {
            (None, None) => self.db.physical_limits(),
            (Some(token), Some(limits)) => {
                let mut state = self.state.lock();
                self.db.configure_physical_limits(token, limits)?;
                self.enforce_energy(&mut state);
                drop(state);
                self.expire_farm();
                self.bump("");
                self.db.physical_limits()
            }
            _ => bail!("inspect the device limits before replacing them"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[test]
    fn both_clocks_bound_acquisition_and_cached_health() {
        let start = SampleTime::capture();
        for limit in [SENSOR_TIMEOUT, READING_TTL] {
            let short = limit - Duration::from_millis(1);
            let end = SampleTime {
                wall: start.wall + short,
                active: start.active + short,
            };
            assert!(start.within(end, limit));
            for delayed in [
                SampleTime {
                    wall: start.wall + limit,
                    ..start
                },
                SampleTime {
                    active: start.active + limit,
                    ..start
                },
            ] {
                assert!(!start.within(delayed, limit));
                assert!(!delayed.within(start, limit));
            }
        }
    }

    #[test]
    fn interrupted_or_backwards_measurement_cannot_rearm_dispatch() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Store::open(home.path().join("profile"), Identity::generate())?;
        let rt = Runtime::new(db, home.path().into(), None)?;
        let sample = Health {
            total_mib: 16000,
            free_mib: 8000,
            idle_secs: Some(700),
            on_ac: Some(true),
            ..Default::default()
        };
        let start = SampleTime::capture();
        let gap = Duration::from_secs(60);
        for invalid in [
            SampleTime {
                wall: start.wall - gap,
                ..start
            },
            SampleTime {
                wall: start.wall + gap,
                ..start
            },
            // Monotonic delay is tested above using a synthetic end.
            // Subtracting from Instant can underflow on a just-booted guest.
            SampleTime {
                active: start.active + gap,
                ..start
            },
        ] {
            rt.pressure(sample.clone());
            assert!(rt.state.lock().fresh_reading(now()));
            rt.pressure_since(sample.clone(), invalid);
            let state = rt.state.lock();
            assert!(!state.fresh_reading(now()));
            assert_eq!(state.health.total_mib, 0);
            assert_eq!(state.health.idle_secs, None);
        }
        Ok(())
    }
}
