//! Apple Silicon IOHID. The process-local reader already serves all monitors,
//! but separate daemons can otherwise rescan the same system services together.
//! Stagger discovery without sharing any hardware data or dispatch decisions.
use super::{Components, DISCOVER_EVERY, Duration, INTERVAL, Instant, Observation, Refresh};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) struct Schedule {
    pid: u32,
    next: Option<Instant>,
    last_good: Option<Instant>,
}

impl Schedule {
    pub(super) fn new(pid: u32) -> Self {
        Self {
            pid,
            next: None,
            last_good: None,
        }
    }

    pub(super) fn initial_delay(&self) -> Duration {
        // Spread consecutive process starts over half a sample interval.
        Duration::from_millis((u64::from(self.pid) * 137) % 251)
    }

    pub(super) fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|at| now >= at)
    }

    pub(super) fn confirmed(&self, now: Instant) -> bool {
        self.last_good
            .and_then(|at| now.checked_duration_since(at))
            .is_some_and(|age| age < DISCOVER_EVERY)
    }

    pub(super) fn observe(
        &mut self,
        kind: Refresh,
        start: Instant,
        elapsed: Duration,
        usable: bool,
    ) {
        if usable {
            if kind == Refresh::Discover {
                // Start before the 30 s limit, leaving room for a retry.
                // Walk eight whole-tick slots in strides of three. Adjacent
                // process IDs get periods differing by at least 1.5 s.
                let lead = INTERVAL * (5 + (self.pid % 8) * 3 % 8);
                self.next = Some(start + (DISCOVER_EVERY - lead));
                self.last_good = Some(start);
            }
        } else {
            // Never extend a previous confirmation on failed or late I/O.
            // Repeated missing reads must not postpone an already due retry.
            let retry = start + elapsed + INTERVAL * (2 + self.pid % 2);
            if kind == Refresh::Discover || self.next.is_none_or(|at| retry < at) {
                self.next = Some(retry);
            }
        }
    }
}

trait Handles {
    fn refresh_all(&mut self);
    fn readings(&self) -> impl Iterator<Item = (&str, Option<f32>)>;
}

impl Handles for Components {
    fn refresh_all(&mut self) {
        // On sysinfo 0.40.5 each ARM component fetches a new IOHID event,
        // clearing its temperature if that event cannot be read.
        for component in self.iter_mut() {
            component.refresh();
        }
    }

    fn readings(&self) -> impl Iterator<Item = (&str, Option<f32>)> {
        self.iter().map(|c| (c.label(), c.temperature()))
    }
}

struct Inventory<H> {
    active: Option<H>,
    // Product label -> readable on this pass. Never stores temperatures.
    required: BTreeMap<String, bool>,
}

impl<H: Handles> Inventory<H> {
    fn new() -> Self {
        Self {
            active: None,
            required: BTreeMap::new(),
        }
    }

    fn read(&mut self, kind: Refresh, open: impl FnOnce() -> Option<H>) -> Option<i16> {
        match kind {
            Refresh::Known => self.active.as_mut()?.refresh_all(),
            Refresh::Discover => {
                // sysinfo's in-place refresh(true) can discard all handles on
                // a failed service lookup, or keep an old handle by label on
                // replacement. Stage a separate inventory. An empty scan fails
                // now, preserving only the ability to try a *new* event later.
                let fresh = open()?;
                fresh.readings().next()?;
                self.active = Some(fresh);
            }
        }

        // Never let losing a hot sensor silently lower the maximum. Ignore
        // permanently unreadable entries, but require every previously readable
        // label. The ARM backend exposes one component per product label.
        for seen in self.required.values_mut() {
            *seen = false;
        }
        let mut hottest = None;
        for (label, value) in self.active.as_ref()?.readings() {
            if let Some(t) = value.filter(|t| t.is_finite() && *t > 0.) {
                if let Some(seen) = self.required.get_mut(label) {
                    *seen = true;
                } else {
                    self.required.insert(label.to_owned(), true);
                }
                hottest = hottest.max(Some(t as i16));
            }
        }
        if self.required.values().any(|seen| !*seen) {
            return None;
        }
        hottest
    }
}

// IOHID service discovery can take much longer than reading known handles.
// Keep one outstanding lookup and do not join a blocked system call on exit.
// A pending lookup never refreshes either of the two freshness clocks.
struct Discovery<H> {
    sensors: Inventory<H>,
    pending: Option<(Instant, Receiver<Option<H>>)>,
}

impl<H: Handles> Discovery<H> {
    fn new() -> Self {
        Self {
            sensors: Inventory::new(),
            pending: None,
        }
    }

    fn sample(
        &mut self,
        kind: Refresh,
        launch: impl FnOnce() -> Option<Receiver<Option<H>>>,
    ) -> Observation {
        if kind == Refresh::Known {
            return self.sensors.read(kind, || unreachable!()).into();
        }
        let Some((inventory_at, receiver)) = &self.pending else {
            let start = Instant::now();
            let Some(receiver) = launch() else {
                return Observation::Reading(None);
            };
            self.pending = Some((start, receiver));
            return Observation::Enumerating;
        };
        let result = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return Observation::Enumerating,
            Err(TryRecvError::Disconnected) => None,
            Ok(result) => result,
        };
        let inventory_at = *inventory_at;
        self.pending = None;
        // Preserve every readable label and any hotter observation from
        // discovery. A cached value alone can never open the gate.
        let staged = self.sensors.read(Refresh::Discover, || result);
        let value = staged.and_then(|old| {
            self.sensors
                .read(Refresh::Known, || unreachable!())
                .map(|now| now.max(old))
        });
        Observation::Refreshed {
            inventory_at,
            value,
        }
    }
}

pub(super) fn sampler() -> impl FnMut(Refresh) -> Observation {
    let mut discovery = Discovery::new();
    move |kind| {
        discovery.sample(kind, || {
            let (tx, rx) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("kithrail-sensor-inventory".into())
                .spawn(move || {
                    let _ = tx.send(Components::new_with_refreshed_list().ok());
                })
                .ok()?;
            Some(rx)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DEADLINE, FRESH_FOR, Health, Latest, Mutex, poll};
    use super::*;
    use Refresh::{Discover, Known};
    use std::collections::BTreeSet;

    #[test]
    fn consecutive_processes_spread_initial_and_periodic_scans() {
        let at = Instant::now();
        let mut starts = BTreeSet::new();
        let mut scans = BTreeSet::new();
        for pid in 100..108 {
            let mut schedule = Schedule::new(pid);
            assert!(schedule.initial_delay() <= INTERVAL / 2);
            starts.insert(schedule.initial_delay());
            assert!(schedule.due(at));
            schedule.observe(Discover, at, Duration::ZERO, true);
            let next = schedule.next.unwrap();
            assert!((at + Duration::from_secs(24)..at + DISCOVER_EVERY).contains(&next));
            scans.insert(next);
        }
        assert_eq!((starts.len(), scans.len()), (8, 8));
    }

    type Rows = &'static [(&'static str, Option<f32>)];
    struct Fake(Rows, Rows);

    impl Handles for Fake {
        fn refresh_all(&mut self) {
            self.0 = self.1;
        }

        fn readings(&self) -> impl Iterator<Item = (&str, Option<f32>)> {
            self.0.iter().copied()
        }
    }

    #[test]
    fn an_outstanding_lookup_never_renews_a_reading_or_the_inventory() {
        let mut discovery = Discovery::new();
        let (tx, rx) = mpsc::sync_channel(1);
        let waiting = discovery.sample(Discover, || Some(rx));
        let at = discovery.pending.as_ref().unwrap().0;
        let mut latest = Latest {
            apple: Some(Schedule::new(0)),
            ..Latest::default()
        };
        latest.update(Discover, at, Duration::ZERO, waiting);
        assert!(!latest.fresh(at));
        let cold: Rows = &[("cpu", Some(36.))];
        let hot: Rows = &[("cpu", Some(93.))];
        tx.send(Some(Fake(cold, hot))).unwrap();
        let read_at = at + Duration::from_secs(2);
        latest.update(
            Discover,
            read_at,
            INTERVAL,
            discovery.sample(Discover, || panic!()),
        );
        assert!(latest.fresh(read_at + INTERVAL));
        assert_eq!(latest.celsius, Some(93));
        assert_eq!(latest.apple.as_ref().unwrap().last_good, Some(at));

        let (_held, receiver) = mpsc::sync_channel(1);
        latest.update(
            Discover,
            read_at + INTERVAL,
            Duration::ZERO,
            discovery.sample(Discover, || Some(receiver)),
        );
        // Polling the outstanding worker cannot queue a second lookup.
        latest.update(
            Discover,
            read_at + FRESH_FOR,
            Duration::ZERO,
            discovery.sample(Discover, || panic!()),
        );
        assert!(!latest.fresh(read_at + FRESH_FOR));
        let expiry = at + DISCOVER_EVERY;
        latest.update(
            Known,
            expiry - INTERVAL,
            Duration::ZERO,
            discovery.sample(Known, || panic!()),
        );
        assert!(latest.fresh(expiry - INTERVAL));
        assert!(!latest.fresh(expiry));
    }

    #[test]
    fn polling_keeps_reading_the_active_sensors_during_a_slow_lookup() {
        for expires in [false, true] {
            let mut discovery = Discovery::new();
            let mut state = Latest {
                apple: Some(Schedule::new(0)),
                ..Latest::default()
            };
            let cold: Rows = &[("cpu", Some(41.))];
            let hot: Rows = &[("cpu", Some(96.))];
            let last = Instant::now() - Duration::from_secs(28);
            state.update(Discover, last, Duration::ZERO, Some(41));
            discovery.sensors.read(Discover, || Some(Fake(cold, hot)));
            let latest = Mutex::new(state);
            let (send, receiver) = mpsc::sync_channel(1);
            let mut receiver = Some(receiver);
            let (_hold, stop) = mpsc::channel();
            let mut discovered = None;
            let mut sample = |at| {
                poll(
                    &mut discovered,
                    &latest,
                    &stop,
                    &mut |kind| discovery.sample(kind, || Some(receiver.take().unwrap())),
                    || at,
                )
                .unwrap();
                let mut health = Health::pending();
                latest.lock().unwrap().apply(&mut health, at);
                health.temperature
            };
            let start = Instant::now();
            assert_eq!(sample(start), Some(96));
            assert_eq!(sample(start + INTERVAL), Some(96));
            if expires {
                // An unresolved scan blocks new readings once the inventory expires.
                assert_eq!(sample(start + Duration::from_secs(2)), None);
                send.send(Some(Fake(cold, cold))).unwrap();
                assert_eq!(sample(start + Duration::from_secs(3)), Some(41));
            } else {
                send.send(Some(Fake(cold, cold))).unwrap();
                // Never erase a simultaneous hot reading from the active sensor.
                assert_eq!(sample(start + INTERVAL * 2), Some(96));
                assert_eq!(sample(start + INTERVAL * 3), Some(41));
            }
        }
    }

    #[test]
    fn discarded_or_late_measurements_cannot_confirm_new_handles() {
        let cold: Rows = &[("cpu", Some(41.)), ("gpu", Some(43.))];
        let hot: Rows = &[("cpu", Some(94.)), ("gpu", Some(45.))];
        let missing: Rows = &[("cpu", Some(41.))];
        for (staged, current, age, latency, expected) in [
            (hot, cold, INTERVAL, Duration::ZERO, Some(94)),
            (cold, hot, INTERVAL, Duration::ZERO, Some(94)),
            (hot, missing, INTERVAL, Duration::ZERO, None),
            (cold, cold, INTERVAL, DEADLINE, None),
            (cold, cold, DISCOVER_EVERY, Duration::ZERO, None),
            (cold, cold, DISCOVER_EVERY - INTERVAL, INTERVAL, None),
        ] {
            let (tx, rx) = mpsc::sync_channel(1);
            let mut discovery = Discovery::new();
            discovery.sample(Discover, || Some(rx));
            let at = discovery.pending.as_ref().unwrap().0;
            tx.send(Some(Fake(staged, current))).unwrap();
            let mut state = Latest {
                apple: Some(Schedule::new(0)),
                ..Latest::default()
            };
            state.update(
                Discover,
                at + age,
                latency,
                discovery.sample(Discover, || panic!()),
            );
            assert_eq!(state.fresh(at + age + latency), expected.is_some());
            assert_eq!(state.celsius, expected);
            assert!(discovery.pending.is_none());
        }
    }

    #[test]
    fn unavailable_lookup_blocks_without_losing_previous_sensor_requirements() {
        let mut discovery = Discovery::<Fake>::new();
        let (tx, rx) = mpsc::sync_channel(1);
        let mut state = Latest {
            apple: Some(Schedule::new(0)),
            ..Latest::default()
        };
        let full: Rows = &[("cpu", Some(42.)), ("gpu", Some(84.))];
        let partial: Rows = &[("cpu", Some(42.))];
        discovery.sample(Discover, || Some(rx));
        tx.send(Some(Fake(full, full))).unwrap();
        let read = |state: &mut Latest, observation| {
            state.update(Discover, Instant::now(), Duration::ZERO, observation);
        };
        read(&mut state, discovery.sample(Discover, || panic!()));
        assert_eq!(state.celsius, Some(84));
        read(&mut state, discovery.sample(Discover, || None));
        assert!(!state.fresh(Instant::now()));
        for response in [None, Some(None), Some(Some(Fake(partial, partial)))] {
            let (tx, rx) = mpsc::sync_channel(1);
            discovery.sample(Discover, || Some(rx));
            if let Some(result) = response {
                tx.send(result).unwrap();
            }
            drop(tx);
            read(&mut state, discovery.sample(Discover, || panic!()));
            assert!(discovery.pending.is_none());
            assert!(!state.fresh(Instant::now()));
            assert_eq!(state.celsius, None);
        }
    }

    #[test]
    fn empty_scan_blocks_until_an_independent_read_and_never_extends_hardware_confirmation() {
        let mut inventory = Inventory::new();
        let mut discovered = None;
        let latest = Mutex::new(Latest {
            apple: Some(Schedule::new(0)),
            ..Latest::default()
        });
        let (_hold, stop) = mpsc::channel();
        let mut health = Health::pending();
        let start = Instant::now();
        let mut tick = |at, scan: Option<Fake>, expected: Option<i16>, calls: &[Refresh]| {
            let mut scan = scan;
            let mut reads = Vec::new();
            poll(
                &mut discovered,
                &latest,
                &stop,
                &mut |kind| {
                    reads.push(kind);
                    inventory.read(kind, || scan.take())
                },
                || at,
            )
            .unwrap();
            assert_eq!(reads, calls);
            latest.lock().unwrap().apply(&mut health, at);
            assert_eq!(health.temperature, expected);
            assert_eq!(health.thermal_pending, expected.is_none());
        };
        tick(start, Some(Fake(&[], &[])), None, &[Discover]);
        tick(start + INTERVAL, None, None, &[]);
        let good = start + INTERVAL * 2;
        tick(
            good,
            Some(Fake(&[("cpu", Some(44.))], &[("cpu", Some(92.))])),
            Some(44),
            &[Discover],
        );
        let failed = good + DISCOVER_EVERY - INTERVAL * 5;
        tick(failed, Some(Fake(&[], &[])), None, &[Known, Discover]);
        tick(failed + INTERVAL, None, Some(92), &[Known]);
        tick(failed + INTERVAL * 2, None, None, &[Known, Discover]);
        tick(failed + INTERVAL * 4, None, None, &[Known, Discover]);
        tick(good + DISCOVER_EVERY, None, None, &[]);
        tick(
            good + DISCOVER_EVERY + INTERVAL,
            Some(Fake(&[("cpu", Some(51.))], &[])),
            Some(51),
            &[Discover],
        );
    }

    #[test]
    fn replacement_uses_new_handles_and_partial_results_never_hide_a_missing_sensor() {
        let mut inventory = Inventory::new();
        let cold = &[("cpu", Some(39.))];
        let hot = &[("cpu", Some(40.)), ("gpu", Some(91.))];
        assert_eq!(
            inventory.read(Discover, || Some(Fake(cold, cold))),
            Some(39)
        );
        let replacement = &[("cpu", Some(96.))];
        assert_eq!(
            inventory.read(Discover, || Some(Fake(replacement, replacement))),
            Some(96)
        );
        assert_eq!(inventory.read(Known, || panic!()), Some(96));
        assert_eq!(inventory.read(Discover, || Some(Fake(hot, hot))), Some(91));
        assert_eq!(inventory.read(Known, || panic!()), Some(91));
        assert_eq!(inventory.read(Discover, || Some(Fake(cold, cold))), None);
        assert_eq!(inventory.read(Known, || panic!()), None);
        let invalid = &[("cpu", Some(40.)), ("gpu", Some(f32::NAN))];
        assert_eq!(
            inventory.read(Discover, || Some(Fake(hot, invalid))),
            Some(91)
        );
        assert_eq!(inventory.read(Known, || panic!()), None);
        assert_eq!(inventory.read(Discover, || Some(Fake(hot, hot))), Some(91));
    }

    #[test]
    fn late_discovery_and_missing_known_reads_trigger_bounded_retries() {
        let mut latest = Latest {
            apple: Some(Schedule::new(1)),
            ..Latest::default()
        };
        let at = Instant::now();
        latest.update(Discover, at, DEADLINE, Some(42));
        let end = at + DEADLINE;
        assert!(!latest.fresh(end));
        assert!(!latest.apple.as_ref().unwrap().due(end + INTERVAL));
        let retry = end + INTERVAL * 3;
        assert!(latest.apple.as_ref().unwrap().due(retry));
        latest.update(Discover, retry, Duration::ZERO, Some(45));
        assert!(latest.fresh(retry));
        assert!(!latest.fresh(retry + FRESH_FOR));
        latest.update(Known, retry + INTERVAL, Duration::ZERO, None);
        assert!(!latest.fresh(retry + INTERVAL));
        latest.update(Known, retry + INTERVAL * 2, Duration::ZERO, None);
        assert!(latest.apple.as_ref().unwrap().due(retry + INTERVAL * 4));
        let expiry = retry + DISCOVER_EVERY;
        latest.update(Known, expiry - INTERVAL, Duration::ZERO, Some(41));
        assert!(latest.fresh(expiry - INTERVAL));
        assert!(!latest.fresh(expiry));
    }
}
