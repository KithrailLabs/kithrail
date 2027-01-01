//! Opt-in extension of the two private Network issue trials. Only the
//! subscription transports are simulated. Keep the actual local workers,
//! guest checks, signed observations and disposable publisher unchanged.
use super::*;
use crate::tests::coverage;
use kithrail_store::{Allowance, Exposure};

const SHARED: &str = "fixture-planning";
const RESERVED: &str = "fixture-reserve";
const PLANNERS: [&str; 2] = ["fixture-first", "fixture-second"];
const BACKUP: &str = "fixture-directed";
pub(super) const PROFILES: usize = PLANNERS.len() + 1;

struct MissingReply {
    binding: Binding,
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl Provider for MissingReply {
    fn binding(&self) -> &Binding {
        &self.binding
    }

    async fn generate(
        &self,
        prompt: &Prompt,
        _: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        let first = self.calls.fetch_add(1, Ordering::SeqCst) == 0;
        ensure!(
            first
                && self.binding.payment.account() == Some(SHARED)
                && prompt
                    .schema
                    .as_ref()
                    .is_some_and(|s| s["properties"]["tasks"].is_object())
                && serde_json::from_str::<Value>(&prompt.prompt)?["untrusted_origin"]["kind"]
                    == "github",
            "expected one included planning request for the imported issue"
        );
        stream(Update::Dispatched);
        bail!("fixture lost the reply after dispatch")
    }
}

pub(super) struct Trial {
    calls: Arc<AtomicUsize>,
    work: Id,
    held: Allowance,
    reserved: Allowance,
}

impl Trial {
    fn prepare(rt: &Runtime, project: &str) -> Result<Self> {
        let view = rt.db.view(project)?;
        let objective = view.objectives.values().next().context("missing issue")?;
        ensure!(
            view.objectives.len() == 1
                && view.needs_plan(objective)
                && !workflow::directed(objective.priority),
            "expected one unplanned routine issue"
        );
        let work = workflow::plan_key(project, &objective.id, objective.revision);
        let mut settings = rt.settings();
        ensure!(
            settings
                .bindings
                .values()
                .all(|b| matches!(b.payment, Payment::Free))
        );
        let expires = now() + 7200;
        for id in PLANNERS.into_iter().chain([BACKUP]) {
            // Deliberately unusable endpoints, no owner account aliases and no
            // refresh credentials. Replace the transports before dispatch.
            let mut binding = coverage::included(project, id, &["plan"]);
            binding.context = 65536;
            binding.payment = Payment::Included {
                account: if id == BACKUP { RESERVED } else { SHARED }.into(),
                overages_disabled: true,
                expires,
            };
            binding.endpoint = if id == BACKUP {
                binding.model = "composer-2.5".into();
                Endpoint::Cursor {
                    node: rt.home.join("absent-node"),
                    adapter: rt.home.join("absent-adapter"),
                }
            } else {
                Endpoint::Codex {
                    executable: rt.home.join("absent-codex"),
                    home: rt.home.join("absent-home"),
                }
            };
            settings.bindings.insert(id.into(), binding);
        }
        let held = rt.db.configure_allowance(
            SHARED,
            Allowance {
                capacity: 8,
                ..Default::default()
            },
        )?;
        let reserved = rt.db.configure_allowance(
            RESERVED,
            Allowance {
                capacity: 5,
                reserve_percent: 100,
                ..Default::default()
            },
        )?;
        rt.configure(settings)?;
        let settings = rt.settings();
        for id in PLANNERS.into_iter().chain([BACKUP]) {
            let binding = &settings.bindings[id];
            coverage::register(&rt.db, project, &settings.projects[project], binding)?;
            ensure!(
                exposure(&rt.db, binding, true).is_ok()
                    && exposure(&rt.db, binding, false).is_ok() == (id != BACKUP),
                "incorrect eligibility before the first planning request"
            );
        }
        let trial = Self {
            calls: Arc::new(AtomicUsize::new(0)),
            work,
            held,
            reserved,
        };
        trial.install(rt)?;
        Ok(trial)
    }

    pub(super) fn install(&self, rt: &Runtime) -> Result<()> {
        let settings = rt.settings();
        let mut state = rt.state.lock();
        for id in PLANNERS.into_iter().chain([BACKUP]) {
            let binding = settings
                .bindings
                .get(id)
                .context("lost fixture model")?
                .clone();
            ensure!(matches!(
                binding.payment,
                Payment::Included {
                    overages_disabled: true,
                    ..
                }
            ));
            state.adapters.insert(
                id.into(),
                Arc::new(MissingReply {
                    binding,
                    calls: self.calls.clone(),
                }),
            );
        }
        Ok(())
    }

    fn check_hold(&self, rt: &Runtime) -> Result<()> {
        let held = rt.db.allowance(SHARED)?;
        let reserved = rt.db.allowance(RESERVED)?;
        ensure!(
            self.calls.load(Ordering::SeqCst) == 1
                && rt.db.account_usage(SHARED)?.tokens.calls == 1
                && rt.db.account_usage(RESERVED)?.tokens.calls == 0
                && held == self.held
                && reserved == self.reserved,
            "the unresolved call changed, repeated, or used the reserve"
        );
        let settings = rt.settings();
        for id in PLANNERS {
            let b = &settings.bindings[id];
            ensure!(
                exposure(&rt.db, b, false).is_ok()
                    && quote_for(&rt.db, b, false, Some(&self.work)).is_err(),
                "an unresolved issue must block both models without exhausting the account"
            );
        }
        Ok(())
    }

    pub(super) fn verify(
        &self,
        rt: &Runtime,
        v: &View,
        c: &Candidate,
        proofs: usize,
        status: &Value,
    ) -> Result<()> {
        self.check_hold(rt)?;
        let accounts = status["accounts"]
            .as_object()
            .context("missing account summary")?;
        ensure!(
            accounts.len() == 2 && accounts.contains_key(SHARED) && accounts.contains_key(RESERVED)
        );
        let usage = rt.db.generation_stats(&v.project)?;
        let local_plan = usage.iter().any(|sample| {
            sample.provider == "local"
                && sample.activity == "Planning"
                && sample.calls > sample.failures + sample.interruptions
        });
        ensure!(
            local_plan
                && v.publication_order.as_slice() == std::slice::from_ref(&c.id)
                && proofs == 3
                && c.authors
                    .iter()
                    .chain(c.reviews.keys())
                    .all(|id| v.agents[id].provider == "local"),
            "the local team did not independently finish the original issue"
        );
        let pending = self
            .held
            .outstanding
            .values()
            .next()
            .context("missing pending call")?;
        println!(
            "KITHRAIL_INCLUDED_OUTAGE {}",
            json!({
                "format":"kithrail/included-outage/v1","owner_restarted":true,
                "hosted_calls":self.calls.load(Ordering::SeqCst),"pending_units":pending.units,
                "pending_micros":pending.micros,"billed_micros":self.held.billed_micros+self.reserved.billed_micros,
                "local_plan":local_plan,"independent_reviews":c.reviews.len(),"guest_proofs":proofs,
                "changes":v.publication_order.len(),"merge":c.receipts[0].merge
            })
        );
        Ok(())
    }
}

pub(super) async fn interrupt_and_restart(
    peers: &mut Vec<Arc<Runtime>>,
    project: &str,
) -> Result<Trial> {
    // The Network fixture has released the challenge with its validators
    // stopped. Drive one request using normal resource checks, then interrupt
    // the owner before the scheduler has a chance to dispatch the fallback.
    let owner = peers.remove(0);
    let mut trial = Trial::prepare(&owner, project)?;
    let monitor = tokio::spawn(owner.clone().monitor());
    let first = tokio::time::timeout(Duration::from_secs(900), async {
        loop {
            if owner.state.lock().jobs.is_empty() {
                if trial.calls.load(Ordering::SeqCst) > 0 {
                    return Ok::<_, anyhow::Error>(());
                }
                ensure!(
                    owner.db.view(project)?.tasks.is_empty(),
                    "the issue bypassed the included planner"
                );
                owner.dispatch()?;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    owner.stop.cancel();
    monitor.await?;
    first.context("timed out waiting for an included planning turn")??;
    let view = owner.db.view(project)?;
    ensure!(view.tasks.is_empty() && view.needs_plan(view.objectives.values().next().unwrap()));
    let ledger = owner.db.allowance(SHARED)?;
    let id = ledger
        .pending_work
        .get(&trial.work)
        .context("issue has no pending reservation")?;
    trial.held.outstanding.insert(
        id.clone(),
        Exposure {
            units: 1,
            micros: 0,
        },
    );
    trial
        .held
        .pending_work
        .insert(trial.work.clone(), id.clone());
    trial.check_hold(&owner)?;
    let who = owner.db.identity().clone();
    let home = owner.home.clone();
    owner
        .peer
        .as_ref()
        .context("missing owner endpoint")?
        .close()
        .await?;
    drop(owner);

    let db = Store::open(home.join("db"), who)?;
    let peer = Peer::loopback(db.clone(), 0).await?;
    let resumed = Runtime::new(db, home, Some(peer))?;
    trial.install(&resumed)?;
    trial.check_hold(&resumed)?;
    ensure!(
        digest(&resumed.db.view(project)?) == digest(&view),
        "signed work changed across restart"
    );
    let address = resumed.peer.as_ref().unwrap().address(project);
    for other in peers.iter() {
        other
            .peer
            .as_ref()
            .context("missing test endpoint")?
            .pair(&address)?;
    }
    peers.insert(0, resumed);
    println!("Recovered one included planning reservation. Resuming the issue on local models.");
    Ok(trial)
}
