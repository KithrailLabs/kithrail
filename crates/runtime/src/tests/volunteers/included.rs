//! Real disposable reruns, scripted subscription replies. Two private reviewers
//! share one allowance, but each gets only its own independent assessment.
use super::*;
use kithrail_store::{Allowance, Exposure};

mod review_dispatch;

#[derive(PartialEq)]
enum Reply {
    Preflight,
    Lost,
    Cancelled,
    Approve,
    CorrectFormat,
}

struct Included {
    reviewer: Arc<ReviewProbe>,
    reply: Reply,
    calls: AtomicU64,
}

#[async_trait]
impl Provider for Included {
    fn binding(&self) -> &Binding {
        self.reviewer.binding()
    }

    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        ensure!(prompt.prompt.contains("boarding.py"));
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.reply == Reply::Preflight {
            return crate::tests::unsent_preflight(self.binding(), prompt, stream).await;
        }
        stream(Update::Dispatched);
        match self.reply {
            Reply::Lost => bail!("review reply timed out"),
            Reply::Cancelled => {
                // A cancellation racing a schema error is still uncertain.
                token.cancel();
                Err(kithrail_providers::InvalidOutput.into())
            }
            Reply::CorrectFormat if index == 0 => {
                stream(Update::Usage {
                    input: 30,
                    output: 9,
                });
                Err(kithrail_providers::InvalidOutput.into())
            }
            _ => self.reviewer.generate(prompt, token, stream).await,
        }
    }
}

fn script(rt: &Runtime, binding: &Binding, reply: Reply) -> Arc<Included> {
    let provider = Arc::new(Included {
        reviewer: probe_for(rt, &binding.id, true, prompts::ReviewProblem::Format),
        reply,
        calls: AtomicU64::new(0),
    });
    rt.state
        .lock()
        .adapters
        .insert(binding.id.clone(), provider.clone());
    provider
}

fn reopen(rt: Arc<Runtime>) -> Result<Arc<Runtime>> {
    let who = rt.db.identity().clone();
    let home = rt.home.clone();
    drop(rt);
    Runtime::new(Store::open(home.join("data"), who)?, home, None)
}

// On two projects backed by the same subscription, a review that cannot
// finish should leave the last call for a review that can.
pub(super) async fn shared_last_call() -> Result<()> {
    let example = || Control::CreateTeamExample {
        providers: ["codex".to_owned()].into(),
    };
    let Scenario {
        first,
        next,
        project: p,
        key,
        _root,
        ..
    } = scenario_for(example()).await?;
    offer(&next, &p)?;
    finish_job(&next).await?;
    next.end_offer("Validated")?;
    sync(&next, &first, &p)?;
    let mut large = coverage::included(&p, "narrow", &["review"]);
    large.context = 2816;
    let account = large.payment.account().unwrap();
    let allowance = |capacity| Allowance {
        capacity,
        ..Default::default()
    };
    first.db.configure_allowance(account, allowance(1))?;
    let a = persistence::profile(&first.db, &p, &large)?;
    let mut settings = first.settings();
    settings.contribution = enabled();
    settings.bindings.insert(large.id.clone(), large.clone());
    first.configure(settings)?;
    let unused = script(&first, &large, Reply::Approve);
    let initial = first.db.allowance(account)?;
    finish_job(&first).await?;
    let waiting = |rt: &Runtime| -> Result<()> {
        let status = rt.dashboard_focused(Some(&p), Some(&key))?;
        let queue = &status["review_queue"][&key];
        assert_eq!(queue["eligible"], 0, "{queue}");
        assert!(
            queue["local"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("2 included calls"),
            "{queue}"
        );
        assert!(queue["local"][0]["hold"].is_null());
        assert!(rt.db.view(&p)?.candidates[&key].reviews.is_empty());
        let recap = rt.recap(Some(&p), true, None, None)?;
        let item = recap["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["candidate"] == key)
            .context("missing recap")?;
        assert_eq!(item["review"]["eligible"], 0);
        Ok(())
    };
    waiting(&first)?;
    assert_eq!(unused.calls.load(Ordering::SeqCst), 0);
    assert_eq!(first.db.allowance(account)?, initial);
    let rt = reopen(first)?;
    // This fixture has no live monitor. Reopening must first wait for a
    // fresh system reading, even if the last review size survived.
    assert_eq!(
        rt.dashboard_focused(Some(&p), Some(&key))?["review_queue"][&key]["eligible"],
        0
    );
    rt.pressure(reading(900));
    waiting(&rt)?;
    let other = scenario_with_peer(example(), Some(&rt)).await?;
    let q = &other.project;
    offer(&other.next, q)?;
    finish_job(&other.next).await?;
    other.next.end_offer("Validated")?;
    sync(&other.next, &rt, q)?;
    let mut small = coverage::sibling(&large, "wide");
    small.context = 8192;
    small.projects = [q.clone()].into();
    let b = persistence::profile(&rt.db, q, &small)?;
    let mut settings = rt.settings();
    settings
        .projects
        .insert(q.clone(), other.first.settings().projects[q].clone());
    settings.bindings.insert(small.id.clone(), small.clone());
    rt.configure(settings)?;
    let wide = script(&rt, &small, Reply::Approve);
    let narrow = script(&rt, &large, Reply::Approve);
    finish_job(&rt).await?;
    assert_eq!(
        wide.calls.load(Ordering::SeqCst),
        1,
        "{:?}",
        rt.state.lock().feed
    );
    assert_eq!(narrow.calls.load(Ordering::SeqCst), 0);
    assert!(rt.db.view(q)?.candidates[&other.key].reviews[&b].approve);
    assert_eq!(rt.db.allowance(account)?.spent, 1);
    assert!(rt.db.view(&p)?.candidates[&key].reviews.is_empty());

    // Increase only the synthetic call allowance. The prior call remains
    // spent and the next scheduler pass resumes without a manual retry.
    rt.db.configure_allowance(account, allowance(3))?;
    assert_eq!(rt.db.allowance(account)?.available(now(), true).units, 2);
    finish_job(&rt).await?;
    assert_eq!(
        narrow.calls.load(Ordering::SeqCst),
        2,
        "{:?}",
        rt.state.lock().feed
    );
    let v = rt.db.view(&p)?;
    let review = &v.candidates[&key].reviews[&a];
    assert!(
        review.approve
            && review.evidence.contains("Section 1 of 2")
            && review.evidence.contains("Section 2 of 2")
    );
    rt.verify(&v, &v.candidates[&key])?;
    let ledger = rt.db.allowance(account)?;
    assert_eq!(ledger.spent, 3);
    assert!(ledger.outstanding.is_empty() && ledger.pending_work.is_empty());
    Ok(())
}

pub(super) async fn review_after_interruption() -> Result<()> {
    let Scenario {
        first,
        next,
        project: p,
        key,
        _root,
        ..
    } = scenario_for(Control::CreateTeamExample {
        providers: ["codex".to_string()].into(),
    })
    .await?;
    offer(&next, &p)?;
    finish_job(&next).await?;
    next.end_offer("Validated")?;
    sync(&next, &first, &p)?;

    let original = coverage::included(&p, "initial", &["review"]);
    let other = coverage::sibling(&original, "alternate");
    let account = original.payment.account().unwrap();
    let one = Exposure {
        units: 1,
        micros: 0,
    };
    first.db.configure_allowance(
        account,
        Allowance {
            capacity: 12,
            ..Default::default()
        },
    )?;
    let a = persistence::profile(&first.db, &p, &original)?;
    let mut settings = first.settings();
    settings.contribution = enabled();
    settings
        .bindings
        .insert(original.id.clone(), original.clone());
    first.configure(settings)?;
    let refused = script(&first, &original, Reply::Preflight);
    let empty = first.db.allowance(account)?;
    finish_job(&first).await?;
    assert_eq!(refused.calls.load(Ordering::SeqCst), 1);
    assert_eq!(first.db.allowance(account)?, empty);
    assert_eq!(first.db.account_usage(account)?.tokens.calls, 0);

    // Reopen to discard the normal preflight delay. This time the request
    // reaches the provider but no answer or usage report arrives.
    let rt = reopen(first)?;
    let lost = script(&rt, &original, Reply::Lost);
    finish_job(&rt).await?;
    assert_eq!(lost.calls.load(Ordering::SeqCst), 1);
    let held = rt.db.allowance(account)?;
    assert_eq!(held.outstanding.len(), 1);
    let first_key = held.outstanding.keys().next().unwrap().clone();
    assert_eq!(held.outstanding[&first_key], one);
    assert_eq!(held.spent, 0);
    let rt = reopen(rt)?;
    let repeat = script(&rt, &original, Reply::Approve);
    assert!(exposure(&rt.db, &original, true).is_ok());
    let count = |rt: &Runtime, expected: usize| -> Result<()> {
        let status = rt.dashboard_focused(Some(&p), Some(&key))?;
        let queue = &status["review_queue"][&key];
        assert_eq!(queue["eligible"], expected, "{queue}");
        Ok(())
    };
    count(&rt, 0)?;
    finish_job(&rt).await?;
    assert_eq!(repeat.calls.load(Ordering::SeqCst), 0);
    assert_eq!(rt.db.allowance(account)?, held);
    assert!(rt.db.view(&p)?.candidates[&key].reviews.is_empty());

    let b = persistence::profile(&rt.db, &p, &other)?;
    let mut settings = rt.settings();
    settings.bindings.insert(other.id.clone(), other.clone());
    rt.configure(settings)?;
    let blocked = script(&rt, &original, Reply::Approve);
    let cancelled = script(&rt, &other, Reply::Cancelled);
    count(&rt, 1)?;
    finish_job(&rt).await?;
    assert_eq!(blocked.calls.load(Ordering::SeqCst), 0);
    assert_eq!(cancelled.calls.load(Ordering::SeqCst), 1);
    let both = rt.db.allowance(account)?;
    assert_eq!(both.outstanding.len(), 2);
    let second_key = both
        .outstanding
        .keys()
        .find(|id| *id != &first_key)
        .unwrap()
        .clone();
    assert_eq!(both.outstanding[&second_key], one);
    let rt = reopen(rt)?;
    let waiting = script(&rt, &original, Reply::CorrectFormat);
    let alternate = script(&rt, &other, Reply::Approve);
    count(&rt, 0)?;
    finish_job(&rt).await?;
    assert_eq!(waiting.calls.load(Ordering::SeqCst), 0);
    assert_eq!(alternate.calls.load(Ordering::SeqCst), 0);
    assert_eq!(rt.db.allowance(account)?, both);
    assert!(rt.db.view(&p)?.candidates[&key].reviews.is_empty());
    let holds = ReviewHolds::read(&rt.db, &p)?;
    assert!(holds.get(&key, &a).is_none() && holds.get(&key, &b).is_none());

    rt.settle_account(account, &second_key, &one)?;
    count(&rt, 1)?;
    finish_job(&rt).await?;
    assert_eq!(alternate.calls.load(Ordering::SeqCst), 1);
    assert_eq!(waiting.calls.load(Ordering::SeqCst), 0);
    assert_eq!(rt.db.allowance(account)?.outstanding, held.outstanding);
    assert!(rt.db.view(&p)?.candidates[&key].reviews[&b].approve);

    // A completed schema rejection allows exactly one guided correction.
    // Its financial hold stays with the owner even after a valid vote.
    rt.settle_account(account, &first_key, &one)?;
    finish_job(&rt).await?;
    assert_eq!(waiting.calls.load(Ordering::SeqCst), 2);
    assert_eq!(waiting.reviewer.guided.load(Ordering::SeqCst), 1);
    let final_ledger = rt.db.allowance(account)?;
    assert_eq!((final_ledger.spent, final_ledger.billed_micros), (4, 0));
    assert_eq!(final_ledger.outstanding.len(), 1);
    assert_eq!(final_ledger.outstanding.values().next(), Some(&one));
    assert_eq!(rt.db.account_usage(account)?.tokens.calls, 5);
    let view = rt.db.view(&p)?;
    let candidate = &view.candidates[&key];
    assert_eq!(candidate.reviews.len(), 2);
    for agent in [a, b] {
        assert!(candidate.reviews[&agent].approve);
        assert!(!candidate.reviews[&agent].reruns.is_empty());
    }
    rt.verify(&view, candidate)?;
    Ok(())
}
