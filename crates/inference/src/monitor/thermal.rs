//! Some hwmon files take seconds to read. Keep those drivers off the
//! CPU, memory and activity path. One thread owns all component handles.
use super::{Duration, Health, Instant};
use std::sync::{Arc, Mutex, Weak, mpsc};
use sysinfo::Components;

mod apple;

const INTERVAL: Duration = Duration::from_millis(500);
const DISCOVER_EVERY: Duration = Duration::from_secs(30);
const DEADLINE: Duration = Duration::from_millis(700);
// Measured from the start of the probe. Allow for the next 750 ms
// coordinator tick within the two-second dispatch stop target.
const FRESH_FOR: Duration = Duration::from_millis(1100);

enum Observation {
    Reading(Option<i16>),
    // Enumeration cannot report a temperature or prolong a previous reading.
    Enumerating,
    Refreshed {
        inventory_at: Instant,
        value: Option<i16>,
    },
}

impl From<Option<i16>> for Observation {
    fn from(value: Option<i16>) -> Self {
        Self::Reading(value)
    }
}

#[derive(Default)]
struct Latest {
    start: Option<Instant>,
    celsius: Option<i16>,
    detected: bool,
    apple: Option<apple::Schedule>,
}

impl Latest {
    fn fresh(&self, now: Instant) -> bool {
        self.start
            .and_then(|at| now.checked_duration_since(at))
            .is_some_and(|age| age < FRESH_FOR)
            && self.apple.as_ref().is_none_or(|s| s.confirmed(now))
    }

    fn update(
        &mut self,
        kind: Refresh,
        start: Instant,
        elapsed: Duration,
        sample: impl Into<Observation>,
    ) {
        let (celsius, inventory_at) = match sample.into() {
            Observation::Enumerating => return,
            Observation::Reading(value) => (value, start),
            Observation::Refreshed {
                inventory_at,
                value,
            } => (value, inventory_at),
        };
        self.detected |= celsius.is_some();
        if let Some(schedule) = &mut self.apple {
            // IOHID cannot distinguish a failed service lookup from an
            // empty machine. Require an actual timely temperature here.
            // Age the inventory from the request, even when the worker was
            // delayed. The value comes from a separate, timed hardware read.
            let age = start.checked_duration_since(inventory_at);
            let total = age.unwrap_or_default().saturating_add(elapsed);
            let usable =
                age.is_some() && total < DISCOVER_EVERY && elapsed < DEADLINE && celsius.is_some();
            schedule.observe(kind, inventory_at.min(start), total, usable);
            self.start = usable.then_some(start);
            self.celsius = celsius.filter(|_| usable);
            return;
        }
        // VMs can have no sensors. Polling zero handles cannot establish an
        // empty inventory after a late scan or recover a once-known sensor.
        let empty = !self.detected && (kind == Refresh::Discover || self.fresh(start));
        self.start = (elapsed < DEADLINE && (empty || celsius.is_some())).then_some(start);
        self.celsius = celsius;
    }

    fn apply(&self, health: &mut Health, now: Instant) {
        health.thermal_pending = !self.fresh(now);
        health.temperature = if health.thermal_pending {
            None
        } else {
            self.celsius
        };
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refresh {
    Known,
    Discover,
}

/// A timely inventory scan can still outlast the previous reading's remaining
/// freshness (500 ms + 699 ms). Refresh known handles just before that scan.
/// Publish each observation independently, with no lock held during I/O.
fn poll<R: Into<Observation>>(
    discovered: &mut Option<Instant>,
    latest: &Mutex<Latest>,
    stop: &mpsc::Receiver<()>,
    sample: &mut impl FnMut(Refresh) -> R,
    now: impl Fn() -> Instant,
) -> Option<Duration> {
    let tick = now();
    let (scan, refresh_known) = {
        let state = latest.lock().ok()?;
        if let Some(schedule) = &state.apple {
            let scan = schedule.due(tick);
            let confirmed = schedule.confirmed(tick);
            if !scan && !confirmed {
                return Some(INTERVAL);
            }
            (scan, scan && confirmed)
        } else {
            let scan =
                discovered.is_none_or(|at| tick.saturating_duration_since(at) >= DISCOVER_EVERY);
            (scan, scan && discovered.is_some() && state.detected)
        }
    };
    let mut read = |kind| {
        let start = now();
        let mut reading = sample(kind).into();
        let end = now();
        let mut state = latest.lock().ok()?;
        // The coordinator may not run between the two reads. Preserve a
        // hotter active sensor on the handover tick. Missing or late new
        // measurements must still close the gate.
        if refresh_known
            && kind == Refresh::Discover
            && let Some(active) = state.celsius
            && let Observation::Refreshed {
                value: Some(value), ..
            } = &mut reading
        {
            *value = (*value).max(active);
        }
        state.update(kind, start, end.checked_duration_since(start)?, reading);
        Some(end)
    };
    if refresh_known {
        // Publish late, missing and hot observations too. Only an independent
        // timely read can restore a usable value, including after sensor loss.
        read(Refresh::Known)?;
        if stop.try_recv() != Err(mpsc::TryRecvError::Empty) {
            return None;
        }
    }
    let end = if scan {
        let end = read(Refresh::Discover)?;
        *discovered = Some(end);
        end
    } else {
        read(Refresh::Known)?
    };
    Some(
        INTERVAL
            .saturating_sub(end.checked_duration_since(tick)?)
            .max(Duration::from_millis(50)),
    )
}

pub(super) struct Probe {
    reader: Arc<Reader>,
}

struct Reader {
    latest: Arc<Mutex<Latest>>,
    // Disconnecting wakes a sleeping worker. Never join a blocked driver.
    _shutdown: mpsc::Sender<()>,
}

impl Probe {
    pub(super) fn new() -> Self {
        // Peer runtimes and temporary benchmark monitors in one process see
        // the same hardware. Concurrent device discovery can stall all their
        // reads. Only share the physical reading, never a dispatch decision.
        static ACTIVE: Mutex<Weak<Reader>> = Mutex::new(Weak::new());
        Self::acquire(&ACTIVE, Self::hardware)
    }

    fn acquire(slot: &Mutex<Weak<Reader>>, launch: impl FnOnce() -> Self) -> Self {
        let mut active = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(reader) = active.upgrade() {
            return Self { reader };
        }
        // Launch never reads a sensor on this thread. The weak reference
        // allows the last monitor to shut down the reader without waiting.
        let probe = launch();
        *active = Arc::downgrade(&probe.reader);
        probe
    }

    fn hardware() -> Self {
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return Self::start_with(Some(apple::Schedule::new(std::process::id())), || {
                Some(apple::sampler())
            });
        }
        Self::start(|| {
            let mut sensors = Components::new().ok()?;
            Some(move |kind| {
                if kind == Refresh::Discover {
                    sensors.refresh(true);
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
        S: FnMut(Refresh) -> Option<i16> + 'static,
    {
        Self::start_with(None, open)
    }

    fn start_with<F, S, R>(apple: Option<apple::Schedule>, open: F) -> Self
    where
        F: FnOnce() -> Option<S> + Send + 'static,
        S: FnMut(Refresh) -> R + 'static,
        R: Into<Observation>,
    {
        let stagger = apple.as_ref().map(|s| s.initial_delay());
        let latest = Arc::new(Mutex::new(Latest {
            apple,
            ..Latest::default()
        }));
        let output = latest.clone();
        let (shutdown, stop) = mpsc::channel();
        // A startup failure leaves the probe pending and dispatch closed.
        let _ = std::thread::Builder::new()
            .name("kithrail-temperature".into())
            .spawn(move || {
                if let Some(delay) = stagger
                    && stop.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Timeout)
                {
                    return;
                }
                let Some(mut sample) = open() else { return };
                let mut discovered = None;
                while let Some(wait) =
                    poll(&mut discovered, &output, &stop, &mut sample, Instant::now)
                {
                    if stop.recv_timeout(wait) != Err(mpsc::RecvTimeoutError::Timeout) {
                        return;
                    }
                }
            });
        Self {
            reader: Arc::new(Reader {
                latest,
                _shutdown: shutdown,
            }),
        }
    }

    pub(super) fn apply(&self, h: &mut Health, now: impl FnOnce() -> Instant) {
        if let Ok(reading) = self.reader.latest.lock() {
            // A new reading can arrive or the old one can expire before
            // we acquire the lock. Sample the clock with the snapshot.
            reading.apply(h, now());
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
    use std::cell::Cell;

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
    fn probe_samples_the_clock_while_holding_the_temperature_snapshot() {
        let before = Instant::now();
        let start = before + Duration::from_millis(5);
        let after = before + Duration::from_millis(10);
        let mut latest = Latest::default();
        latest.update(Refresh::Discover, before, Duration::ZERO, Some(40));
        let (shutdown, _stop) = mpsc::channel();
        let probe = Probe {
            reader: Arc::new(Reader {
                latest: Arc::new(Mutex::new(latest)),
                _shutdown: shutdown,
            }),
        };
        let pending = Some("Waiting for a fresh temperature reading");
        let hot = Some("Thermal pressure");
        let tick = Duration::from_millis(1);
        // A caller paused at 'before' can see a sample that began at
        // 'start' when it resumes at 'after'. Using 'before' would reject it.
        for (value, elapsed, now, expected, hold) in [
            (Some(45), tick, after, Some(45), None),
            (Some(85), tick, after, Some(85), hot),
            (None, tick, after, None, pending),
            (Some(45), tick, before, None, pending),
            (Some(45), DEADLINE - tick, start + DEADLINE, Some(45), None),
            (Some(45), DEADLINE, start + DEADLINE, None, pending),
            (
                Some(45),
                DEADLINE + tick,
                start + DEADLINE + tick,
                None,
                pending,
            ),
            (Some(45), tick, start + FRESH_FOR - tick, Some(45), None),
            (Some(45), tick, start + FRESH_FOR, None, pending),
        ] {
            let snapshot = &probe.reader.latest;
            snapshot
                .lock()
                .unwrap()
                .update(Refresh::Known, start, elapsed, value);
            let mut health = ready();
            let mut sampled = false;
            probe.apply(&mut health, || {
                assert!(matches!(
                    snapshot.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                sampled = true;
                now
            });
            assert!(sampled);
            assert_eq!(health.temperature, expected);
            check(&health, hold);
        }
    }

    #[test]
    fn only_a_timely_temperature_or_a_completed_empty_inventory_can_clear_the_gate() {
        let at = Instant::now();
        let pending = Some("Waiting for a fresh temperature reading");
        let mut state = Latest::default();
        let mut health = ready();
        state.apply(&mut health, at);
        check(&health, pending);
        state.update(Refresh::Discover, at, Duration::ZERO, None);
        state.apply(&mut health, at);
        check(&health, None);
        state.update(Refresh::Known, at, Duration::ZERO, Some(85));
        state.apply(&mut health, at);
        check(&health, Some("Thermal pressure"));
        state.update(Refresh::Known, at, DEADLINE, Some(25));
        state.apply(&mut health, at + DEADLINE);
        check(&health, pending);
        assert!(health.temperature.is_none());
        state.update(Refresh::Known, at, Duration::ZERO, Some(60));
        state.apply(&mut health, at);
        check(&health, None);
        assert_eq!(health.temperature, Some(60));
        state.apply(&mut health, at + FRESH_FOR);
        check(&health, pending);
        assert!(health.temperature.is_none());
        state.update(Refresh::Discover, at, Duration::ZERO, None);
        state.apply(&mut health, at);
        check(&health, pending);
        state.update(Refresh::Known, at, Duration::ZERO, Some(55));
        state.apply(&mut health, at);
        check(&health, None);
    }

    #[test]
    fn a_quick_empty_poll_cannot_clear_a_late_or_expired_empty_inventory() {
        let mut state = Latest::default();
        let mut health = ready();
        let start = Instant::now();
        for elapsed in [DEADLINE, Duration::ZERO] {
            state.update(Refresh::Discover, start, elapsed, None);
            let at = start
                + if elapsed == DEADLINE {
                    elapsed + Duration::from_millis(50)
                } else {
                    FRESH_FOR
                };
            state.update(Refresh::Known, at, Duration::ZERO, None);
            state.apply(&mut health, at);
            check(&health, Some("Waiting for a fresh temperature reading"));
            state.update(Refresh::Discover, at, Duration::ZERO, None);
            state.update(Refresh::Known, at + INTERVAL, Duration::ZERO, None);
            state.apply(&mut health, at + INTERVAL);
            check(&health, None);
        }
    }

    #[test]
    fn timely_rediscovery_uses_a_new_measurement_while_the_inventory_scan_runs() {
        let initial = Instant::now();
        let mut discovered = Some(initial);
        let tick = initial + DISCOVER_EVERY;
        let current = Cell::new(tick);
        let latest = Mutex::new(Latest::default());
        latest
            .lock()
            .unwrap()
            .update(Refresh::Known, tick - INTERVAL, Duration::ZERO, Some(66));
        let (_shutdown, stop) = mpsc::channel();
        let mut health = ready();
        let scan_start = tick + Duration::from_millis(8);
        let end = scan_start + Duration::from_millis(699);
        let wait = poll(
            &mut discovered,
            &latest,
            &stop,
            &mut |kind| match kind {
                Refresh::Known => {
                    current.set(scan_start);
                    Some(53)
                }
                Refresh::Discover => {
                    current.set(end);
                    // The old 66 C sample would already have expired.
                    assert!(end - (tick - INTERVAL) > FRESH_FOR);
                    latest.try_lock().unwrap().apply(&mut health, end);
                    check(&health, None);
                    assert_eq!(health.temperature, Some(53));
                    Some(58)
                }
            },
            || current.get(),
        );
        assert_eq!(wait, Some(Duration::from_millis(50)));
        assert_eq!(discovered, Some(end));
        latest.lock().unwrap().apply(&mut health, end);
        check(&health, None);
        assert_eq!(health.temperature, Some(58));
        latest
            .lock()
            .unwrap()
            .apply(&mut health, scan_start + FRESH_FOR);
        check(&health, Some("Waiting for a fresh temperature reading"));
    }

    #[test]
    fn rediscovery_preserves_unsafe_or_missing_readings_until_a_new_valid_observation() {
        let pending = Some("Waiting for a fresh temperature reading");
        let hot = Some("Thermal pressure");
        // Known temperature and latency, gate during scan, scan result and
        // latency, gate after scan. Exercise both independent deadlines.
        for (known, pre_ms, during, scanned, scan_ms, after) in [
            (Some(45), 700, pending, Some(45), 700, pending),
            (None, 1, pending, None, 1, pending),
            (Some(85), 1, hot, Some(85), 1, hot),
            (Some(48), 1, None, Some(85), 5, hot),
            (Some(48), 1, None, None, 5, pending),
            (Some(48), 1, None, Some(51), 700, pending),
            (Some(48), 1, pending, Some(51), 1100, pending),
            (None, 1, pending, Some(51), 10, None),
        ] {
            let initial = Instant::now();
            let mut discovered = Some(initial);
            let tick = initial + DISCOVER_EVERY;
            let current = Cell::new(tick);
            let latest = Mutex::new(Latest::default());
            latest.lock().unwrap().update(
                Refresh::Known,
                tick - INTERVAL,
                Duration::ZERO,
                Some(32),
            );
            let (_shutdown, stop) = mpsc::channel();
            let mut health = ready();
            let mut calls = vec![];
            poll(
                &mut discovered,
                &latest,
                &stop,
                &mut |kind| {
                    calls.push(kind);
                    match kind {
                        Refresh::Known => {
                            current.set(tick + Duration::from_millis(pre_ms));
                            known
                        }
                        Refresh::Discover => {
                            current.set(current.get() + Duration::from_millis(scan_ms));
                            latest.try_lock().unwrap().apply(&mut health, current.get());
                            check(&health, during);
                            scanned
                        }
                    }
                },
                || current.get(),
            )
            .unwrap();
            assert_eq!(calls, [Refresh::Known, Refresh::Discover]);
            latest.lock().unwrap().apply(&mut health, current.get());
            check(&health, after);
            // A subsequent late poll still cannot reopen the gate.
            for elapsed in [DEADLINE, Duration::from_millis(2)] {
                current.set(current.get() + INTERVAL);
                poll(
                    &mut discovered,
                    &latest,
                    &stop,
                    &mut |kind| {
                        assert_eq!(kind, Refresh::Known);
                        current.set(current.get() + elapsed);
                        Some(40)
                    },
                    || current.get(),
                )
                .unwrap();
                latest.lock().unwrap().apply(&mut health, current.get());
                check(&health, if elapsed == DEADLINE { pending } else { None });
            }
        }
    }

    #[test]
    fn discovery_is_periodic_and_ordinary_polls_do_one_read() {
        for temperature in [None, Some(42)] {
            let start = Instant::now();
            let latest = Mutex::new(Latest::default());
            let (_shutdown, stop) = mpsc::channel();
            let mut discovered = None;
            for i in 0..=120 {
                let at = start + INTERVAL * i;
                let mut reads = vec![];
                let wait = poll(
                    &mut discovered,
                    &latest,
                    &stop,
                    &mut |kind| {
                        reads.push(kind);
                        temperature
                    },
                    || at,
                );
                assert_eq!(wait, Some(INTERVAL));
                if i % 60 != 0 {
                    assert_eq!(reads, [Refresh::Known]);
                } else if i == 0 || temperature.is_none() {
                    assert_eq!(reads, [Refresh::Discover]);
                } else {
                    assert_eq!(reads, [Refresh::Known, Refresh::Discover]);
                }
            }
        }
    }

    #[test]
    fn shutdown_during_a_known_sensor_read_skips_rediscovery() {
        let start = Instant::now();
        let latest = Mutex::new(Latest::default());
        latest
            .lock()
            .unwrap()
            .update(Refresh::Known, start, Duration::ZERO, Some(41));
        let (shutdown, stop) = mpsc::channel();
        let mut shutdown = Some(shutdown);
        let mut discovered = Some(start);
        let wait = poll(
            &mut discovered,
            &latest,
            &stop,
            &mut |kind| {
                assert_eq!(kind, Refresh::Known);
                drop(shutdown.take().unwrap());
                Some(42)
            },
            || start + DISCOVER_EVERY,
        );
        assert_eq!(wait, None);
        assert_eq!(discovered, Some(start));
    }

    #[test]
    fn same_process_monitors_share_one_reader_until_the_last_monitor_leaves() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let slot = Mutex::new(Weak::new());
        let launches = AtomicUsize::new(0);
        let launch = || {
            launches.fetch_add(1, Ordering::Relaxed);
            Probe::start(|| None::<fn(Refresh) -> Option<i16>>)
        };
        let barrier = Barrier::new(4);
        let mut monitors = std::thread::scope(|scope| {
            let handles = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        Probe::acquire(&slot, launch)
                    })
                })
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(launches.load(Ordering::Relaxed), 1);
        let first = monitors.pop().unwrap();
        let now = Instant::now();
        first
            .reader
            .latest
            .lock()
            .unwrap()
            .update(Refresh::Known, now, Duration::ZERO, Some(85));
        drop(first);
        for peer in &monitors {
            let mut h = ready();
            peer.apply(&mut h, || now);
            check(&h, Some("Thermal pressure"));
            peer.apply(&mut h, || now + FRESH_FOR);
            check(&h, Some("Waiting for a fresh temperature reading"));
            assert!(h.temperature.is_none());
        }
        drop(monitors);
        assert!(slot.lock().unwrap().upgrade().is_none());
        let replacement = Probe::acquire(&slot, launch);
        assert_eq!(launches.load(Ordering::Relaxed), 2);
        let mut h = ready();
        replacement.apply(&mut h, || now);
        check(&h, Some("Waiting for a fresh temperature reading"));
    }

    #[test]
    fn a_stalled_driver_never_owns_the_snapshot_lock_or_delays_shutdown() {
        let (started, wait) = mpsc::channel();
        let (release, stalled) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let probe = Probe::start(move || {
            Some(move |_| {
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
            probe.apply(&mut health, Instant::now);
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
