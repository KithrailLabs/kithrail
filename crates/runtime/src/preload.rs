//! Hand off a loaded model to the next job for a few seconds. This avoids
//! recompiling GPU kernels between onboarding, classification and development.
//! Never carry a session across project, adapter, review or policy boundaries.
use super::*;
use std::time::Instant;

const GRACE: Duration = Duration::from_secs(5);

pub(crate) struct Warm {
    pub job: Job,
    pub since: Instant,
}

impl Warm {
    fn fresh(&self, next: &Job) -> bool {
        self.since.elapsed() < GRACE
            && !self.job.token.is_cancelled()
            && !next.token.is_cancelled()
            && self.job.project == next.project
            && self.job.spec == next.spec
            && self.job.epoch == next.epoch
            && matches!(
                next.op,
                Operation::Plan { .. } | Operation::Implement { .. }
            )
            && self
                .job
                .provider
                .as_ref()
                .zip(next.provider.as_ref())
                .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
    }
    async fn release(self) {
        if let Some(worker) = self.job.provider {
            worker.unload().await;
        }
    }
}
/// Split the device's CPU budget across the enabled CPU workers that could
/// run together. Leave one core for the host and VM overhead on a shared
/// machine. The live pressure checks and the user's thread cap still apply.
fn cpu_share(cores: u16, ceiling: u8, parallel: usize) -> u16 {
    if parallel < 2 {
        return u16::MAX;
    }
    let budget = usize::from(cores) * usize::from(ceiling) / 100;
    let available = budget.saturating_sub(usize::from(ceiling < 100));
    (available / parallel).max(1) as u16
}

impl Runtime {
    pub(crate) async fn prepare_local(&self, next: &Job) {
        let mut cache = self.warm.lock().await;
        if let Some(warm) = cache.take()
            && !warm.fresh(next)
        {
            warm.release().await;
        }
        drop(cache);
        let Some(worker) = &next.provider else { return };
        let share = {
            let state = self.state.lock();
            let rules = &state.settings.contribution;
            let parallel = state
                .adapters
                .values()
                .filter(
                    |p| matches!(&p.binding().endpoint, Endpoint::Local { worker } if !worker.gpu),
                )
                .take(usize::from(rules.slots.min(rules.provider_slots.local)))
                .count();
            state.cap_review_threads(cpu_share(
                state.health.cores,
                rules.max_cpu_percent,
                parallel,
            ))
        };
        worker.prepare_cpu(share).await;
    }
    fn may_keep(&self, job: &Job) -> bool {
        if self.stop.is_cancelled() || job.token.is_cancelled() {
            return false;
        }
        let Some(worker) = job.provider.as_ref() else {
            return false;
        };
        let state = self.state.lock();
        let current = state.adapters.get(&worker.binding().id);
        state.fresh_reading(now())
            && state.focus.policy.projects.includes(&job.project)
            && current.is_some_and(|w| Arc::ptr_eq(w, worker))
            && job
                .blocked(&state.settings.contribution, &state.health, now())
                .is_none()
    }
    pub(crate) async fn finish_local(&self, job: &Job, success: bool) {
        let mut cache = self.warm.lock().await;
        if success
            && matches!(job.op, Operation::Connect | Operation::Plan { .. })
            && job
                .binding_id()
                .is_some_and(|id| self.state.lock().workers.contains_key(id))
            && self.may_keep(job)
        {
            // Concurrent local workers can finish in either order. Only one
            // idle model may stay resident, even with several active slots.
            if let Some(previous) = cache.replace(Warm {
                job: job.clone(),
                since: Instant::now(),
            }) {
                previous.release().await;
            }
        } else if let Some(worker) = job.provider.as_ref() {
            worker.unload().await;
        }
    }
    pub(crate) async fn trim_idle_worker(&self, force: bool) {
        let mut cache = self.warm.lock().await;
        if cache
            .as_ref()
            .is_some_and(|w| force || w.since.elapsed() >= GRACE || !self.may_keep(&w.job))
            && let Some(warm) = cache.take()
        {
            warm.release().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::cpu_share;

    #[test]
    fn simultaneous_cold_loads_share_cores_before_pressuring_the_host() {
        assert_eq!(cpu_share(10, 85, 1), u16::MAX);
        assert_eq!(cpu_share(10, 85, 2), 3);
        assert_eq!(cpu_share(10, 85, 3), 2);
        assert_eq!(cpu_share(10, 100, 2), 5);
        assert_eq!(cpu_share(0, 85, 2), 1);
        assert_eq!(cpu_share(2, 60, 16), 1);
    }
}
