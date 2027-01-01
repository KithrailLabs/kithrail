//! Apple Silicon IOHID. The process-local reader already serves all monitors,
//! but separate daemons can otherwise rescan the same system services together.
//! Stagger discovery without sharing any hardware data or dispatch decisions.
use super::{Components, DISCOVER_EVERY, Duration, INTERVAL, Instant, Refresh};
use std::collections::BTreeMap;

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

pub(super) fn sampler() -> impl FnMut(Refresh) -> Option<i16> {
    let mut sensors = Inventory::new();
    move |kind| sensors.read(kind, || Components::new_with_refreshed_list().ok())
}

#[cfg(test)]
mod tests {
    use super::super::{DEADLINE, FRESH_FOR, Health, Latest, Mutex, mpsc, poll};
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
