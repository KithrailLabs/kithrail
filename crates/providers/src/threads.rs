//! A host pressure cutoff is immediate. The next cold model load can use
//! fewer CPU threads, even when another local adapter takes the next task.
//! No change to the user's configured ceiling is persisted.
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct ThreadBudget {
    reduced: Option<(u16, Instant)>,
}
impl ThreadBudget {
    pub(super) fn current(&self, limit: u16, now: Instant) -> u16 {
        self.reduced
            .filter(|(_, at)| now.saturating_duration_since(*at) < Duration::from_secs(300))
            .map_or(limit, |(n, _)| n.min(limit))
    }
    pub(super) fn interrupt(&mut self, limit: u16, now: Instant) {
        self.reduced = Some((self.current(limit, now).div_ceil(2), now));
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
}
