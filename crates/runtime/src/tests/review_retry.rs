use super::*;
use crate::workflow::review_retry::{interrupted, prefer_available};

fn review(model: &str) -> (DispatchRank, Job) {
    let mut binding = local("rail", &["review"]);
    binding.model = model.into();
    binding.id = model.into();
    if let Endpoint::Local { worker } = &mut binding.endpoint {
        worker.model = model.into();
    }
    let who = workflow::identity("node", &binding);
    let job = Job {
        project: "rail".into(),
        task: Some("schedule".into()),
        agent: Some(who.clone()),
        spec: "revision".into(),
        epoch: 1,
        start: now(),
        key: format!("rail/review/change/{who}"),
        op: Operation::Review {
            candidate: "change".into(),
        },
        token: CancellationToken::new(),
        provider: Some(Arc::new(PendingUse(binding))),
    };
    (
        DispatchRank::Work {
            urgency: 1,
            submitted: std::cmp::Reverse(1),
            step: kithrail_scheduler::WorkStep::Review { weight: 1000 },
            priority: Priority::Directed,
        },
        job,
    )
}

#[test]
fn only_preempted_generations_yield_and_each_counts_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let rt = Runtime::new(
        Store::open(dir.path().join("data"), Identity::generate())?,
        dir.path().into(),
        None,
    )?;
    rt.state.lock().settings.contribution.enabled = true;
    let choices = [review("qwen3-4b-q4"), review("qwen3-1.7b-q8")];
    let choice = || prefer_available(&choices, 0, &rt.state.lock().retry, now());
    let interrupt = |idle, load, generating: bool| {
        let mut job = choices[0].1.clone();
        job.token = CancellationToken::new();
        {
            let mut s = rt.state.lock();
            s.health = Health::default();
            s.jobs.insert(job.key.clone(), job.clone());
            s.progress.insert(
                job.key.clone(),
                Progress {
                    phase: generating.then_some("Reading prompt"),
                    ..Default::default()
                },
            );
        }
        for _ in 0..4 {
            rt.pressure(Health {
                cpu_pct: load,
                ..volunteers::reading(idle)
            });
        }
        assert!(job.token.is_cancelled());
    };
    interrupt(0, 20, true);
    interrupt(700, 98, false);
    assert!(rt.state.lock().retry.is_empty());
    interrupt(700, 98, true);
    assert_eq!(choice(), 0);
    interrupt(700, 98, true);
    assert_eq!(choice(), 1);
    let delayed = rt.state.lock().retry.clone();
    assert_eq!(prefer_available(&choices[..1], 0, &delayed, now()), 0);
    assert_eq!(prefer_available(&choices, 0, &delayed, now() + 901), 0);
    Ok(())
}

#[test]
fn a_review_keeps_its_scope_and_billing_route_and_cannot_increase_memory() {
    let original = review("qwen3-1.7b-q8");
    let alternate = review("qwen3-0.6b-q8");
    let bigger = review("qwen3-4b-q4");
    let mut other_task = alternate.clone();
    other_task.1.task = Some("another".into());
    let mut other_epoch = alternate.clone();
    other_epoch.1.epoch += 1;
    let mut other_spec = alternate.clone();
    other_spec.1.spec = "replacement".into();
    let mut elsewhere = alternate.clone();
    elsewhere.1.project = "other".into();
    let mut other = alternate.clone();
    other.1.op = Operation::Review {
        candidate: "replacement".into(),
    };
    let mut billed = alternate.clone();
    let mut endpoint = billed.1.provider.as_ref().unwrap().binding().clone();
    endpoint.payment = Payment::Included {
        account: "subscription".into(),
        overages_disabled: true,
        expires: u64::MAX,
    };
    billed.1.provider = Some(Arc::new(PendingUse(endpoint)));
    let mut delays = Map::new();
    let key = &original.1.key;
    interrupted(&mut delays, key, 1);
    interrupted(&mut delays, key, 2000);
    assert_eq!(
        prefer_available(&[original.clone(), alternate.clone()], 0, &delays, 2000),
        0
    );
    interrupted(&mut delays, key, 2100);
    let restricted = [
        original.clone(),
        bigger,
        elsewhere,
        other,
        billed,
        other_task.clone(),
        other_epoch,
        other_spec,
    ];
    assert_eq!(prefer_available(&restricted, 0, &delays, 2101), 0);
    let jobs = [other_task, original, alternate.clone()];
    assert_eq!(prefer_available(&jobs, 1, &delays, 2101), 2);
    interrupted(&mut delays, &alternate.1.key, 2102);
    interrupted(&mut delays, &alternate.1.key, 2103);
    assert_eq!(prefer_available(&jobs, 1, &delays, 2104), 1);
}
