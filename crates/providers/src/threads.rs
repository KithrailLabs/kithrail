//! A host pressure cutoff is immediate. The next cold model load can use
//! fewer CPU threads, even when another local adapter takes the next task.
//! No change to the user's configured ceiling is persisted.
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct ThreadBudget {
    reduced: Option<(u16, Instant)>,
    running: Option<u16>,
}
impl ThreadBudget {
    pub(super) fn current(&self, limit: u16, now: Instant) -> u16 {
        self.reduced
            .filter(|(_, at)| now.saturating_duration_since(*at) < Duration::from_secs(300))
            .map_or(limit, |(n, _)| n.min(limit))
    }
    pub(super) fn interrupt(&mut self, limit: u16, now: Instant) {
        // A cold retry can still be generating when the previous reduction
        // expires. Base its next reduction on what that process actually used.
        let ceiling = self.running.map_or(limit, |n| n.min(limit));
        self.reduced = Some((self.current(ceiling, now).div_ceil(2), now));
    }
}

/// The adapter's model slot serializes requests. Keep this guard inside
/// that slot's lock and clear it on every exit, including a dropped future.
/// No budget lock is held during inference.
#[must_use]
pub(super) struct Running<'a>(&'a Mutex<ThreadBudget>);

pub(super) fn running(budget: &Mutex<ThreadBudget>, threads: u16) -> Running<'_> {
    let mut state = budget.lock().unwrap_or_else(|p| p.into_inner());
    debug_assert!(state.running.is_none());
    state.running = Some(threads);
    Running(budget)
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).running = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_reduces_cold_load_threads_without_enlarging_a_grant() {
        let mut budget = ThreadBudget::default();
        let now = Instant::now();
        assert_eq!(budget.current(4, now), 4);
        budget.interrupt(4, now);
        assert_eq!(budget.current(4, now), 2);
        assert_eq!(budget.current(1, now), 1);
        let retry = now + Duration::from_secs(28);
        budget.interrupt(4, retry);
        assert_eq!(budget.current(4, retry), 1);
        budget.interrupt(4, retry);
        assert_eq!(budget.current(4, now + Duration::from_secs(301)), 1);
        assert_eq!(budget.current(4, retry + Duration::from_secs(300)), 4);
    }

    #[test]
    fn pressure_after_the_retry_window_halves_the_live_pool() {
        let now = Instant::now();
        for spacing in [299, 300, 301, 520] {
            let budget = Mutex::new(ThreadBudget::default());
            let mut launch = now;
            let mut observed = Vec::new();
            for _ in 0..4 {
                let threads = budget.lock().unwrap().current(4, launch);
                observed.push(threads);
                let _active = running(&budget, threads);
                let hit = launch + Duration::from_secs(spacing - 15);
                budget.lock().unwrap().interrupt(4, hit);
                launch = hit + Duration::from_secs(15);
            }
            assert_eq!(observed, [4, 2, 1, 1], "spacing {spacing}");
            let idle = launch + Duration::from_secs(300);
            assert_eq!(budget.lock().unwrap().current(4, idle), 4);
            // Pressure on a different model after our request was dropped
            // should use our normal limit again.
            budget.lock().unwrap().interrupt(4, idle);
            assert_eq!(budget.lock().unwrap().current(4, idle), 2);
        }
    }
}
