use super::*;
use crate::workflow::review_retry::{interrupted, prefer_available};

#[test]
fn current_call_reports_only_its_cpu_pool_and_first_nonempty_text() {
    use std::time::Instant;
    let mut p = Progress::default();
    let at = Instant::now();
    p.begin_turn(true);
    p.loading_child = Some(19123);
    p.cpu_threads = Some(2);
    let scope = serde_json::to_value(&p).unwrap();
    assert_eq!(scope["cpu_threads"], 2);
    assert!(scope.get("loading_child").is_none());
    assert!(scope.get("prompt_started").is_none());
    p.local_ready(Some(2), at);
    assert!(p.loading_child.is_none());
    assert!(!p.text_bytes(0, at));
    assert_eq!(p.phase, Some("Reading prompt"));
    assert_eq!(p.first_text_ms, None);
    assert!(p.text_bytes(4, at + Duration::from_millis(325)));
    assert!(!p.text_bytes(3, at + Duration::from_millis(600)));
    assert!(p.text_bytes(125, at + Duration::from_secs(2)));
    assert_eq!(p.first_text_ms, Some(325));
    assert_eq!(p.response_bytes, 132);
    p.finish_turn();
    assert_eq!(p.cpu_threads, None);
    p.begin_turn(true);
    assert_eq!(p.first_text_ms, None);
    assert_eq!(p.response_bytes, 0);
    p.local_ready(None, at);
    assert!(p.text_bytes(1, at));
    assert_eq!((p.cpu_threads, p.first_text_ms), (None, Some(0)));
    p.finish_turn();
    p.begin_turn(true);
    p.local_ready(Some(1), at);
    p.finish_turn(); // interrupted before any text
    assert!(p.first_text_ms.is_none() && p.prompt_started.is_none());
    p.begin_turn(false);
    assert!(p.text_bytes(19, at + Duration::from_secs(120)));
    assert_eq!((p.cpu_threads, p.first_text_ms), (None, None));
    assert_eq!(p.turns, 4);
}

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
fn cpu_pressure_during_guest_checks_stops_work_without_halving_inference_threads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let rt = Runtime::new(
        Store::open(dir.path().join("data"), Identity::generate())?,
        dir.path().into(),
        None,
    )?;
    let mut binding = local("rail", &["review"]);
    if let Endpoint::Local { worker } = &mut binding.endpoint {
        worker.gpu = false;
        worker.threads = 4;
    }
    let cpu = Arc::new(kithrail_providers::Adapter::new(binding)?);
    {
        let mut state = rt.state.lock();
        state.settings.contribution.enabled = true;
        state.adapters.insert("local".into(), cpu.clone());
    }
    let add = |model: &str, phase| {
        let (_, mut job) = review(model);
        job.provider = Some(cpu.clone());
        let mut state = rt.state.lock();
        state.progress.insert(
            job.key.clone(),
            Progress {
                phase,
                ..Default::default()
            },
        );
        state.jobs.insert(job.key.clone(), job.clone());
        job.token
    };
    let pressure = || {
        rt.pressure(Health {
            cpu_pct: 98,
            ..volunteers::reading(700)
        })
    };
    let vm = add("qwen3-1.7b-q8", None);
    assert_eq!(pressure().len(), 1);
    assert!(vm.is_cancelled());
    assert!(rt.state.lock().health.cpu_pressure.is_some());
    assert_eq!(cpu.retry_threads(), None);
    assert!(rt.state.lock().retry.is_empty());

    // Another review in the same sampling interval can still be generating.
    let vm = add("qwen3-1.7b-q8", None);
    let active = add("qwen3-0.6b-q8", Some("Reading prompt"));
    assert_eq!(pressure().len(), 1);
    assert!(vm.is_cancelled() && active.is_cancelled());
    assert_eq!(cpu.retry_threads(), Some(2));
    pressure();
    assert_eq!(cpu.retry_threads(), Some(2));
    let loading = add("qwen3-0.6b-q8", Some("Loading weights"));
    pressure();
    assert!(loading.is_cancelled());
    assert_eq!(cpu.retry_threads(), Some(1));
    Ok(())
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
    interrupt(700, 98, true);
    let key = &choices[0].1.key;
    let mut delays = rt.state.lock().retry.clone();
    let until = workflow::load_retry::until(&delays, key, now()).expect("local delay");
    assert!(
        until <= now() + 45,
        "only one strike per running generation"
    );
    workflow::load_retry::completed(&mut delays, &choices[0].1);
    assert_eq!(prefer_available(&choices, 0, &delays, now()), 0);
    assert!(delays.is_empty());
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
