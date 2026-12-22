//! Fill gaps in the connected local roster only after scheduling project work.
//! Reserve starts before launching the worker. Cancellation, failure, and a
//! daemon restart all leave the same bounded, device-private record.
use super::*;
use kithrail_providers::Payment;

const HISTORY: &str = "idle-benchmarks/v1";
const DAY: u64 = 86400;

fn starts(db: &Store, at: u64) -> Result<Map<u64>> {
    let mut recent = db.local::<Map<u64>>(HISTORY)?.unwrap_or_default();
    // A clock adjustment backwards cannot release a slot.
    recent.retain(|_, start| at.saturating_sub(*start) < DAY);
    Ok(recent)
}

impl Runtime {
    pub(crate) fn idle_test_status(&self, limit: u8, at: u64) -> Result<Value> {
        let starts = starts(&self.db, at)?;
        let mut times = starts.values().copied().collect::<Vec<_>>();
        times.sort_unstable();
        let next = (limit > 0 && times.len() >= usize::from(limit))
            .then(|| times[times.len() - usize::from(limit)].saturating_add(DAY));
        Ok(json!({"starts": starts.len(), "next_slot":next}))
    }
}

pub(super) struct Reservation<'a> {
    configuration: &'a CancellationToken,
    provider: &'a Arc<dyn Provider>,
    key: Id,
}
impl Reservation<'_> {
    // The caller holds the same lock that admits work and applies limits.
    pub(super) fn commit(
        self,
        db: &Store,
        state: &Inner,
        job: &Job,
        worker: &Arc<dyn Provider>,
    ) -> Result<()> {
        let rules = &state.settings.contribution;
        let at = now();
        ensure!(
            !self.configuration.is_cancelled()
                && Arc::ptr_eq(self.provider, worker)
                && state.installation.is_none()
                && state.offer.is_none()
                && state.focus.policy.projects.includes(&job.project)
                && matches!(worker.binding().payment, Payment::Free)
                && job.local()
                && job.blocked(rules, &state.health, at).is_none()
                && !job.token.is_cancelled(),
            "idle benchmark eligibility changed"
        );
        let mut recent = starts(db, at)?;
        ensure!(
            recent.len() < usize::from(rules.idle_benchmarks) && !recent.contains_key(&self.key),
            "idle benchmark already reserved or daily limit reached"
        );
        recent.insert(self.key, at);
        db.set_local(HISTORY, &recent)
    }
}

struct CandidateTest {
    project: Id,
    provider: Arc<dyn Provider>,
    review: bool,
    edits: bool,
}

#[derive(Default)]
pub(crate) struct IdleTests(Vec<CandidateTest>);

impl IdleTests {
    pub(crate) fn offer(
        &mut self,
        project: &str,
        provider: &Arc<dyn Provider>,
        agent: &Agent,
        trusted: bool,
    ) {
        let b = provider.binding();
        if matches!(b.endpoint, Endpoint::Local { .. })
            && matches!(b.payment, Payment::Free)
            && !b.disabled
            && !agent.capabilities.is_empty()
        {
            self.0.push(CandidateTest {
                project: project.to_owned(),
                provider: provider.clone(),
                review: trusted && agent.capabilities.contains("review"),
                edits: agent.capabilities.contains("implement"),
            });
        }
    }

    pub(crate) fn start(
        self,
        rt: &Arc<Runtime>,
        settings: &Settings,
        configuration: &CancellationToken,
        free: u64,
    ) -> Result<()> {
        if self
            .0
            .iter()
            .all(|c| free < workflow::model_memory(c.provider.binding()))
        {
            return Ok(());
        }
        // Avoid walking every stored receipt on every scheduler wake.
        rt.state
            .lock()
            .retry
            .insert(IDLE_SCAN.into(), now().saturating_add(60));
        let recent = starts(&rt.db, now())?;
        if recent.len() >= usize::from(settings.contribution.idle_benchmarks) {
            return Ok(());
        }
        let tokens = settings.max_tokens;
        for suite in [Suite::Review, Suite::Edits, Suite::General] {
            for c in &self.0 {
                let b = c.provider.binding();
                if (matches!(suite, Suite::Review) && !c.review)
                    || (matches!(suite, Suite::Edits) && !c.edits)
                    || free < workflow::model_memory(b)
                {
                    continue;
                }
                let Endpoint::Local { worker } = &b.endpoint else {
                    continue;
                };
                let (conditions, complete) = match suite {
                    Suite::Review => (
                        Conditions::new(worker, review::suite()?, tokens.min(review::TOKENS)),
                        rt.review_measurement(&b.endpoint, tokens)?.is_some(),
                    ),
                    Suite::Edits => (
                        Conditions::new(worker, edits::suite()?, tokens.min(edits::TOKENS)),
                        rt.edit_measurement(&b.endpoint, tokens)?.is_some(),
                    ),
                    Suite::General => (
                        Conditions::general(worker),
                        rt.measurement(&b.endpoint)?.is_some(),
                    ),
                };
                let Ok(conditions) = conditions else { continue };
                let key = conditions.key();
                if complete || recent.contains_key(&key) {
                    continue;
                }
                let view = rt.db.view(&c.project)?;
                return rt.start_measurement(
                    &view,
                    &b.id,
                    suite,
                    Some(Reservation {
                        configuration,
                        provider: &c.provider,
                        key,
                    }),
                );
            }
        }
        Ok(())
    }
}
