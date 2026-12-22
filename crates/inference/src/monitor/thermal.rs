//! Some hwmon files take seconds to read. Keep those drivers off the
//! CPU, memory and activity path. One thread owns all component handles.
use super::{Duration, Health, Instant};
use std::sync::{Arc, Mutex, mpsc};
use sysinfo::Components;

const INTERVAL: Duration = Duration::from_millis(500);
const DEADLINE: Duration = Duration::from_millis(700);
// Measured from the start of the probe. Allow for the next 750 ms
// coordinator tick within the two-second dispatch stop target.
const FRESH_FOR: Duration = Duration::from_millis(1100);

#[derive(Default)]
struct Latest {
    start: Option<Instant>,
    celsius: Option<i16>,
    detected: bool,
}

impl Latest {
    fn update(&mut self, start: Instant, elapsed: Duration, celsius: Option<i16>) {
        self.detected |= celsius.is_some();
        // An empty inventory is normal on a VM. Losing a known sensor,
        // or returning late, cannot establish a safe temperature.
        self.start = (elapsed < DEADLINE && (!self.detected || celsius.is_some())).then_some(start);
        self.celsius = celsius;
    }

    fn apply(&self, health: &mut Health, now: Instant) {
        health.thermal_pending = self
            .start
            .and_then(|at| now.checked_duration_since(at))
            .is_none_or(|age| age >= FRESH_FOR);
        health.temperature = if health.thermal_pending {
            None
        } else {
            self.celsius
        };
    }
}

pub(super) struct Probe {
    latest: Arc<Mutex<Latest>>,
    // Disconnecting wakes a sleeping worker. Never join a blocked driver.
    _shutdown: mpsc::Sender<()>,
}

impl Probe {
    pub(super) fn new() -> Self {
        Self::start(|| {
            let mut sensors = Components::new().ok()?;
            let mut discovered: Option<Instant> = None;
            Some(move || {
                if discovered.is_none_or(|at| at.elapsed() >= Duration::from_secs(30)) {
                    sensors.refresh(true);
                    discovered = Some(Instant::now());
                } else {
                    for sensor in sensors.iter_mut() {
                        sensor.refresh();
                    }
                }
                sensors
                    .iter()
                    .filter_map(|c| c.temperature())
                    .filter(|t| t.is_finite() && *t > 0.)
                    .map(|t| t as i16)
                    .max()
            })
        })
    }

    fn start<F, S>(open: F) -> Self
    where
        F: FnOnce() -> Option<S> + Send + 'static,
        S: FnMut() -> Option<i16> + 'static,
    {
        let latest = Arc::new(Mutex::new(Latest::default()));
        let output = latest.clone();
        let (shutdown, stop) = mpsc::channel();
        // A startup failure leaves the probe pending and dispatch closed.
        let _ = std::thread::Builder::new()
            .name("kithrail-temperature".into())
            .spawn(move || {
                let Some(mut sample) = open() else { return };
                loop {
                    let start = Instant::now();
                    let reading = sample();
                    let elapsed = start.elapsed();
                    let Ok(mut state) = output.lock() else { return };
                    state.update(start, elapsed, reading);
                    drop(state);
                    let wait = INTERVAL
                        .saturating_sub(elapsed)
                        .max(Duration::from_millis(50));
                    if stop.recv_timeout(wait) != Err(mpsc::RecvTimeoutError::Timeout) {
                        return;
                    }
                }
            });
        Self {
            latest,
            _shutdown: shutdown,
        }
    }

    pub(super) fn apply(&self, h: &mut Health, now: Instant) {
        if let Ok(reading) = self.latest.lock() {
            reading.apply(h, now);
        } else {
            h.temperature = None;
            h.thermal_pending = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Contribution;

    fn ready() -> Health {
        Health {
            total_mib: 16384,
            free_mib: 8192,
            cores: 4,
            on_ac: Some(true),
            idle_secs: Some(900),
            ..Health::pending()
        }
    }

    fn check(health: &Health, reason: Option<&str>) {
        let rules = Contribution {
            enabled: true,
            ..Default::default()
        };
        for local in [true, false] {
            assert_eq!(rules.blocked(health, 0, local), reason);
            assert_eq!(rules.automatic_guest_blocked(health, 0, local), reason);
        }
        assert_eq!(health.total_mib, 16384);
        assert_eq!(health.idle_secs, Some(900));
    }

    #[test]
    fn only_a_timely_temperature_or_a_completed_empty_inventory_can_clear_the_gate() {
        let at = Instant::now();
        let pending = Some("Waiting for a fresh temperature reading");
        let mut state = Latest::default();
        let mut health = ready();
        state.apply(&mut health, at);
        check(&health, pending);
        state.update(at, Duration::ZERO, None);
        state.apply(&mut health, at);
        check(&health, None);
        state.update(at, Duration::ZERO, Some(85));
        state.apply(&mut health, at);
        check(&health, Some("Thermal pressure"));
        state.update(at, DEADLINE, Some(25));
        state.apply(&mut health, at + DEADLINE);
        check(&health, pending);
        assert!(health.temperature.is_none());
        state.update(at, Duration::ZERO, Some(60));
        state.apply(&mut health, at);
        check(&health, None);
        assert_eq!(health.temperature, Some(60));
        state.apply(&mut health, at + FRESH_FOR);
        check(&health, pending);
        assert!(health.temperature.is_none());
        state.update(at, Duration::ZERO, None);
        state.apply(&mut health, at);
        check(&health, pending);
        state.update(at, Duration::ZERO, Some(55));
        state.apply(&mut health, at);
        check(&health, None);
    }

    #[test]
    fn a_stalled_driver_never_owns_the_snapshot_lock_or_delays_shutdown() {
        let (started, wait) = mpsc::channel();
        let (release, stalled) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let probe = Probe::start(move || {
            Some(move || {
                started.send(()).unwrap();
                stalled.recv_timeout(Duration::from_secs(5)).unwrap();
                finished.send(()).unwrap();
                Some(42)
            })
        });
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        let start = Instant::now();
        let mut health = ready();
        for _ in 0..3 {
            probe.apply(&mut health, Instant::now());
            check(&health, Some("Waiting for a fresh temperature reading"));
        }
        drop(probe);
        assert!(start.elapsed() < DEADLINE);
        release.send(()).unwrap();
        done.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            wait.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }
}
