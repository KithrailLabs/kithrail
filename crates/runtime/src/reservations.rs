//! Keep scheduled work charged while a VM boots or a model is still
//! loading. Two passes can easily see the same host sample. A subsequent
//! sample may already include a completed allocation, so charging the
//! full hold against that reading again would count it twice.
use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Load {
    pub memory_mib: u64,
    pub disk_mib: u64,
}

impl Load {
    /// Headroom before admitting new jobs. The dashboard uses the same
    /// floors and disk as dispatch, including with external model providers.
    pub fn available(settings: &Settings, health: &Health) -> Self {
        Self {
            memory_mib: health
                .free_mib
                .saturating_sub(u64::from(settings.contribution.min_free_mib)),
            disk_mib: settings.vm.as_ref().map_or(0, |vm| {
                kithrail_isolation::free_mib(&vm.scratch)
                    .unwrap_or_default()
                    .saturating_sub(u64::from(vm.limits.min_free_mib))
            }),
        }
    }

    pub fn fits(self, need: Self) -> bool {
        self.memory_mib >= need.memory_mib && self.disk_mib >= need.disk_mib
    }

    pub fn shortfall(self, need: Self) -> Option<String> {
        let (resource, required, available) = if self.memory_mib < need.memory_mib {
            ("memory", need.memory_mib, self.memory_mib)
        } else if self.disk_mib < need.disk_mib {
            ("disk space", need.disk_mib, self.disk_mib)
        } else {
            return None;
        };
        Some(format!(
            "Needs {required} MiB of {resource}, {available} MiB available after reserves"
        ))
    }
}

#[derive(Debug, Clone, Default)]
struct Pool {
    held: u64,
    left: u64,
}

impl Pool {
    fn usable(&self, live: u64) -> u64 {
        // Bound by both the most recent reading and the unassigned
        // part of the budget that admitted the existing jobs.
        if self.held == 0 {
            live
        } else {
            live.min(self.left)
        }
    }
    fn debit(&mut self, live: u64, amount: u64) {
        if amount == 0 {
            return;
        }
        self.left = self.usable(live) - amount;
        self.held += amount;
    }
    fn credit(&mut self, amount: u64) {
        self.held -= amount;
        self.left += amount;
    }
}

#[derive(Clone, Default)]
pub(crate) struct Reservations {
    held: Map<Load>,
    memory: Pool,
    disk: Pool,
}

impl Reservations {
    pub fn remaining(&self, live: Load) -> Load {
        Load {
            memory_mib: self.memory.usable(live.memory_mib),
            disk_mib: self.disk.usable(live.disk_mib),
        }
    }
    pub fn fits(&self, key: &str, live: Load, need: Load) -> bool {
        !self.held.contains_key(key) && self.remaining(live).fits(need)
    }

    pub fn acquire(&mut self, key: &str, live: Load, need: Load) -> bool {
        if !self.fits(key, live, need) {
            return false;
        }
        if need != Load::default() {
            self.memory.debit(live.memory_mib, need.memory_mib);
            self.disk.debit(live.disk_mib, need.disk_mib);
            self.held.insert(key.into(), need);
        }
        true
    }
    pub fn release(&mut self, key: &str) {
        if let Some(need) = self.held.remove(key) {
            self.memory.credit(need.memory_mib);
            self.disk.credit(need.disk_mib);
        }
    }
    pub fn for_job(&self, key: &str) -> Option<Load> {
        self.held.get(key).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn load(memory_mib: u64, disk_mib: u64) -> Load {
        Load {
            memory_mib,
            disk_mib,
        }
    }

    #[test]
    fn unchanged_sample_cannot_fund_two_boots() {
        let mut pool = Reservations::default();
        let sample = load(4096, 8192);
        let job = load(3000, 5000);
        assert!(pool.acquire("first", sample, job));
        assert_eq!(pool.for_job("first"), Some(job));
        assert!(!pool.acquire("first", sample, load(1, 1)));
        assert!(!pool.acquire("second", sample, job));
        assert!(!pool.acquire("second", sample, load(1000, 3193)));
        assert!(!pool.acquire("second", sample, load(1097, 2000)));
        // A new sample that reflects the VM's actual allocations does not
        // charge them again. Neither failed request consumed any capacity.
        let after = load(1096, 3192);
        assert!(pool.acquire("second", after, after));
        assert!(pool.acquire("publisher", after, Load::default()));
        assert!(!pool.acquire("third", sample, load(1, 0)));
        pool.release("second");
        pool.release("second");
        assert!(!pool.acquire("third", sample, load(1097, 0)));
        pool.release("first");
        assert!(pool.acquire("third", load(8192, 16384), load(8192, 16384)));
    }

    #[test]
    fn explanations_use_the_same_capacity_as_dispatch() {
        let mut pool = Reservations::default();
        let live = load(7141, 4096);
        let writer = load(2560, 512);
        assert!(pool.acquire("review", live, load(6144, 512)));
        let remaining = pool.remaining(live);
        assert_eq!(remaining, load(997, 3584));
        assert_eq!(
            remaining.shortfall(writer).as_deref(),
            Some("Needs 2560 MiB of memory, 997 MiB available after reserves")
        );
        for sample in [live, load(8192, 1024), load(997, 256)] {
            assert_eq!(
                pool.remaining(sample).shortfall(writer).is_none(),
                pool.fits("writer", sample, writer)
            );
        }
        pool.release("review");
        assert!(pool.remaining(live).shortfall(writer).is_none());
        assert_eq!(
            pool.remaining(load(3000, 128)).shortfall(writer).as_deref(),
            Some("Needs 512 MiB of disk space, 128 MiB available after reserves")
        );
        assert!(pool.remaining(writer).shortfall(writer).is_none());
    }

    #[test]
    fn live_shortfall_blocks_and_model_only_jobs_leave_disk_untouched() {
        let mut pool = Reservations::default();
        assert!(pool.acquire("connecting", load(6000, 0), load(1200, 0)));
        assert!(!pool.acquire("check", load(1200, 16000), load(1500, 1000)));
        assert!(pool.acquire("check", load(1500, 16000), load(1500, 12000)));
        assert!(!pool.acquire("next", load(9000, 16000), load(1, 1)));
        pool.release("connecting");
        assert!(!pool.acquire("next", load(4000, 16000), load(1000, 4001)));
        assert!(pool.acquire("next", load(4000, 16000), load(1000, 4000)));
        pool.release("check");
        pool.release("next");
        assert!(pool.held.is_empty());
    }
}
