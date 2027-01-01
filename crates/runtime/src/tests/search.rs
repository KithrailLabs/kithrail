//! End-to-end acceptance of a rejected optimization, its correction, and
//! evidence recovery. Real guests and authenticated sync. The model replies
//! and one dishonest passing validation are deterministic test inputs.
use super::exchange::{signal, write};
use super::persistence::{numeric, open, plan, profile, sync};
use super::*;
use kithrail_isolation::Report;
use std::fs;

const BASE: &str = include_str!("../../../../examples/search/search.py");
const HARNESS: &str = include_str!("../../../../examples/search/check_search.py");
const FAST: &str = "def rank(query, matches):\n    return [i for i, score in sorted(matches, key=lambda x: (-x[1], x[0]))]\n";
const FIX: &str = "def rank(query, matches):\n    return [i for i, score in sorted(matches, key=lambda x: -x[1])]\n";
const OBJECTIVE: &str = "Make catalog search faster. Preserve the input order of equal scores. Leave a verified proposal.";

fn fixture(path: &Path) -> Result<ProjectSpec> {
    fs::create_dir_all(path)?;
    git(path, &["init", "-q", "-b", "main"])?;
    fs::write(path.join("search.py"), BASE)?;
    fs::write(path.join("check_search.py"), HARNESS)?;
    git(path, &["add", "search.py", "check_search.py"])?;
    git(path, &["commit", "-qm", "Pinned search inputs"])?;
    let mut spec = ProjectSpec::observe(
        "Catalog search",
        "Ranking must preserve ties in every query.",
    );
    spec.allowed_providers.insert("cursor".into());
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "fixture/demo".into(),
        branch: "main".into(),
        revision: git(path, &["rev-parse", "HEAD"])?,
        inputs: vec!["search.py".into(), "check_search.py".into()],
        excluded: vec![],
        writable: vec!["search.py".into()],
        generated: vec![],
    });
    spec.protected_paths.push("demo/check_search.py".into());
    for (name, mode) in [("p95", "time"), ("stable", "order")] {
        spec.checks.push(Check {
            name: name.into(),
            repo: "demo".into(),
            argv: vec![
                "python3".into(),
                "-B".into(),
                "check_search.py".into(),
                mode.into(),
            ],
            expected_stdout: (mode == "order")
                .then(|| "All 1000 queries preserved the original order".into()),
            capture_after_stdout: None,
            visual: false,
        });
    }
    spec.check()?;
    Ok(spec)
}

struct SearchWorker {
    binding: Binding,
    correct: bool,
}

#[async_trait]
impl Provider for SearchWorker {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(&self, p: &Prompt, _: &CancellationToken, _: Stream) -> Result<Completion> {
        let data: Value = serde_json::from_str(&p.prompt)?;
        let fields = &p.schema.as_ref().context("missing task schema")?["properties"];
        let answer = if fields.get("verdict").is_some() {
            ensure!(
                data["reproduction"]
                    .as_array()
                    .is_some_and(|a| a.len() == 2 && a.iter().all(|f| f["passed"] == true)),
                "missing independent ordering and timing results"
            );
            ensure!(
                data.get("paths").is_none(),
                "review exposed the file inventory"
            );
            ensure!(
                !p.prompt.contains("Both protected checks"),
                "a prior review leaked"
            );
            json!({"verdict":"approve","source_line":1,
                "evidence":"Both protected checks passed. Sorting on the score alone retains the source order for ties."})
        } else {
            if self.correct {
                let feedback = data["previous_findings"].to_string();
                ensure!(
                    feedback.contains("station0") && feedback.contains("Stable order"),
                    "handoff missing the failing query and ordering requirement: {feedback}"
                );
            }
            json!({"action":"submit","path":"","arguments":"","tool":"",
                "summary":"Remove the redundant catalog lookup and rank the available matches directly.",
                "edits":[{"repo":"demo","path":"search.py","remove":false,
                "content":if self.correct{FIX}else{FAST}}]})
        };
        Ok(Completion {
            text: answer.to_string(),
            input: 59,
            output: 45,
            millis: 90,
            peak_mib: 0,
        })
    }
}

async fn step(rt: &Arc<Runtime>, p: &str, task: &str, op: Operation, correct: bool) -> Result<()> {
    let v = rt.db.view(p)?;
    let worker = if matches!(op, Operation::Validate { .. } | Operation::Reproduce { .. }) {
        None
    } else {
        let settings = rt.settings();
        Some(
            settings
                .bindings
                .values()
                .next()
                .context("no worker")?
                .clone(),
        )
    };
    let job = Job {
        key: id(),
        project: p.into(),
        task: Some(task.into()),
        spec: digest(&v.spec),
        epoch: v.epoch,
        start: now(),
        op,
        token: CancellationToken::new(),
        agent: worker
            .as_ref()
            .map(|b| workflow::identity(&rt.db.identity().id(), b)),
        provider: worker
            .map(|binding| Arc::new(SearchWorker { binding, correct }) as Arc<dyn Provider>),
    };
    rt.perform(&job).await
}

async fn idle(rt: &Runtime) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(120), async {
        while !rt.state.lock().jobs.is_empty() {
            if rt.state.lock().offer.is_some() {
                volunteers::sample_while_idle(rt, 700);
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await?;
    Ok(())
}

/// A signed pass from the designated validator cannot substitute for the
/// reviewers' own private runs. This fixture is deliberately misleading.
fn dishonest_pass(rt: &Runtime, p: &str, key: &str) -> Result<()> {
    let v = rt.db.view(p)?;
    let c = &v.candidates[key];
    let mut checks = vec![];
    for check in &v.spec.checks {
        let report = Report {
            version: 2,
            spec: c.spec.clone(),
            artifact: c.artifact.clone(),
            check: check.name.clone(),
            recipe: digest(check),
            status: 0,
            stdout: check.expected_stdout.clone().unwrap_or_else(|| "12".into()),
            stderr: String::new(),
            millis: 4,
            truncated: false,
            screenshot: None,
            reviewer: None,
        };
        checks.push(Finding {
            check: check.name.clone(),
            passed: true,
            failure: None,
            proof: rt.db.put(p, &serde_json::to_vec(&report)?)?,
        });
    }
    rt.event(
        p,
        Action::Validate {
            candidate: key.into(),
            checks,
        },
    )?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "five loopback nodes and private guests running the 1000-query corpus"]
async fn search_rejection_credit_handoff_and_recovery() -> Result<()> {
    exercise(None, None).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "driven by the optional Kithrail Network handoff test, using private guests and a local CPU model"]
async fn verified_search_during_optional_outage() -> Result<()> {
    let exchange = super::exchange::directory()?;
    exercise(Some(&exchange), None).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "uses private guests and a disposable local wallet before the first review"]
async fn rejected_finding_before_repair() -> Result<()> {
    exercise(None, Some(Enrollment::Disposable)).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "requires the optional private wallet fixture and short-lived search guests"]
async fn paired_rejected_finding() -> Result<()> {
    exercise(None, Some(Enrollment::Network)).await
}

enum Enrollment {
    Disposable,
    Network,
}

async fn exercise(exchange: Option<&Path>, enrollment: Option<Enrollment>) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("repo");
    let spec = fixture(&repo)?;
    let owner = open(&dir.path().join("owner"), Identity::generate()).await?;
    let p = owner.db.create(spec.clone())?;
    let mut peers = vec![];
    for name in ["finder", "witness", "replacement", "second-reviewer"] {
        let peer = open(&dir.path().join(name), Identity::generate()).await?;
        let ticket = owner.db.invite(
            &p,
            Grant {
                device: peer.db.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            600,
        )?;
        peer.db.join(&owner.db.identity().id(), &ticket)?;
        peers.push(peer);
    }
    let [finder, witness, replacement, other] = peers.as_slice() else {
        unreachable!()
    };
    owner.db.append(&p, Action::Pause { paused: true })?;
    let roster = || super::super::independence::ReviewGroups::Independent {
        groups: std::iter::once(&owner)
            .chain(&peers)
            .map(|r| vec![r.db.identity().id()])
            .collect(),
        exclude: vec![],
    };
    let preview = owner.review_groups(&p, Some(roster()), None)?;
    owner.review_groups(
        &p,
        Some(roster()),
        preview["approval"].as_str().map(str::to_owned),
    )?;
    owner.db.append(&p, Action::Pause { paused: false })?;
    let mut agents = vec![];
    for (i, rt) in std::iter::once(&owner).chain(&peers).enumerate() {
        let mut a = Assignment::new(spec.clone()).with_validation();
        if i == 0 {
            a.roots.insert("demo".into(), repo.clone());
        } else {
            sync(rt, &owner, &p).await?;
            a.replicated_input = true;
        }
        let mut settings = Settings {
            contribution: enabled(),
            vm: Some(environment(&rt.home)?),
            max_generations: 2,
            ..Default::default()
        };
        if i == 2 {
            a.validation = false;
            settings.contribution.enabled = false;
            agents.push(String::new());
        } else {
            let b = if i == 3 {
                let mut b = mixed::bindings(rt, &p, 2)?.remove("cursor").unwrap();
                b.skills = ["implement".to_owned()].into();
                b
            } else {
                local(&p, if i == 0 { &["implement"] } else { &["review"] })
            };
            settings.bindings.insert(b.id.clone(), b.clone());
            agents.push(profile(&rt.db, &p, &b)?);
        }
        settings.projects.insert(p.clone(), a);
        rt.configure(settings)?;
        if i > 0 {
            sync(&owner, rt, &p).await?;
        }
    }
    let preview = owner.preview_share(&p, None, "", 0).await?;
    owner.share(&p, preview["id"].as_str()).await?;
    fs::write(repo.join("search.py"), "A person's unsaved draft\n")?;
    owner
        .control(Control::Baseline { project: p.clone() })
        .await?;
    idle(&owner).await?;
    let baseline = owner.dashboard(Some(&p))?["baseline"].clone();
    let before = baseline["checks"][0]["output"]
        .as_str()
        .context("missing baseline")?
        .trim()
        .parse::<f64>()?;
    ensure!(
        baseline["passed"] == true && before > 120.0,
        "baseline: {baseline}"
    );
    println!("Pinned inputs, 1000 queries, baseline p95 {before} ms");
    let response = owner
        .control(Control::Objective {
            project: p.clone(),
            title: OBJECTIVE.into(),
            priority: Priority::Directed,
            from_baseline: None,
            goal: Some(numeric(&spec)),
        })
        .await?;
    let goal = response["objective"].as_str().unwrap();
    let briefing = owner.attestation(&p, goal, None)?;
    let wallet = match &enrollment {
        Some(Enrollment::Network) => Some(crate::rewards::tests::WalletFixture::pair(finder)?),
        Some(Enrollment::Disposable) => {
            crate::rewards::tests::pair_disposable(finder)?;
            None
        }
        None => None,
    };
    if enrollment.is_some() {
        let registration = finder.rewards(RewardRequest::Registration {
            project: p.clone(),
            agent: agents[1].clone(),
        })?;
        if let Some(wallet) = &wallet {
            wallet.write("registration.json", &registration)?;
            wallet.write("farm-brief.json", &briefing)?;
        }
    }
    let challenge = if let Some(dir) = exchange {
        write(dir, "brief.json", &briefing)?;
        signal(dir, "request").await?
    } else {
        "1".repeat(64)
    };
    let attested = |rt: &Runtime| rt.attestation(&p, goal, Some(challenge.clone()));
    assert!(attested(&owner).is_err());
    let task = plan(&owner.db, &p, goal, false)?;
    let implement = |name: &str| Operation::Implement {
        attempt: name.into(),
        score: 95000,
    };
    step(&owner, &p, &task, implement("unstable"), false).await?;
    let bad = owner.db.view(&p)?.attempts["unstable"]
        .result
        .clone()
        .context("no first proposal")?;
    sync(other, &owner, &p).await?;
    dishonest_pass(other, &p, &bad)?;
    sync(&owner, other, &p).await?;
    sync(finder, &owner, &p).await?;
    step(
        finder,
        &p,
        &task,
        Operation::Review {
            candidate: bad.clone(),
        },
        false,
    )
    .await?;
    sync(&owner, finder, &p).await?;
    let v = owner.db.view(&p)?;
    let c = &v.candidates[&bad];
    assert_eq!(c.gate(v.epoch, &v.spec), Gate::Rejected);
    assert_eq!(c.failures().count(), 1);
    assert!(c.reviews[&agents[1]].blocking);
    let rejection = &c.reviews[&agents[1]];
    assert_eq!(rejection.reruns.len(), 2);
    assert!(rejection.evidence.contains("1 of 2 checks."));
    assert!(
        rejection
            .evidence
            .contains("Stable order failed for station0")
    );
    assert!(!rejection.evidence.contains("p95"));
    assert!(v.review_accuracy(c, &agents[1]).is_none());
    assert!(owner.verify(&v, c).is_err());
    assert!(attested(&owner).is_err());
    let handoff = |rt: &Runtime, agent: &str, kind: ContributionKind, acknowledge_private| {
        rt.rewards(RewardRequest::Handoff {
            project: p.clone(),
            candidate: bad.clone(),
            agent: agent.into(),
            kind: Some(kind),
            contribution: None,
            acknowledge_private,
        })
    };
    let found = ContributionKind::FoundRegression;
    assert!(handoff(finder, &agents[1], found, true).is_err());
    let reproduce = Operation::Reproduce {
        candidate: bad.clone(),
    };
    for r in [&owner, finder] {
        assert!(step(r, &p, &task, reproduce.clone(), false).await.is_err());
    }

    sync(witness, &owner, &p).await?;
    volunteers::offer(witness, &p)?;
    witness.pressure(volunteers::reading(700));
    witness.dispatch()?;
    idle(witness).await?;
    assert_eq!(witness.offer_status()?["summary"]["checks"], 1);
    witness.end_offer("Completed rerun")?;
    sync(&owner, witness, &p).await?;
    let v = owner.db.view(&p)?;
    let run = &v.reproductions[&bad];
    let record = &run.findings[0];
    assert!(record.credited());
    assert_eq!(record.finder, agents[1]);
    assert_eq!(run.device, witness.db.identity().id());
    if enrollment.is_some() {
        sync(finder, &owner, &p).await?;
        sync(witness, &owner, &p).await?;
        assert!(handoff(finder, &agents[1], found, false).is_err());
        assert!(handoff(finder, &agents[1], ContributionKind::Approved, true).is_err());
        assert!(
            handoff(
                witness,
                "device",
                ContributionKind::ReproducedRegression,
                true
            )
            .is_err()
        );
        let bundle = handoff(finder, &agents[1], found, true)?;
        let envelope: WorkHandoff = serde_json::from_value(bundle.clone())?;
        envelope.verify(&finder.db.identity().id())?;
        assert_eq!(bundle, handoff(finder, &agents[1], found, true)?);
        let contribution = bundle["receipt"]["value"]["contribution"]
            .as_str()
            .context("missing finder part")?;
        let binding = if let Some(wallet) = &wallet {
            wallet.write("handoff.json", &bundle)?;
            wallet.roster(&owner, &p, goal)?;
            wallet.challenge()?
        } else {
            "7".repeat(64)
        };
        let mut expected = None;
        for (name, rt) in [("owner", &owner), ("finder", finder), ("witness", witness)] {
            let observation = rt.confirm_finding(&p, &bad, contribution, &binding)?;
            observation.verify(REGRESSION_DOMAIN, &rt.db.identity().id())?;
            assert!(
                observation
                    .verify(ATTESTATION_DOMAIN, &rt.db.identity().id())
                    .is_err()
            );
            let item = &observation.value;
            let result = &item.result;
            assert_eq!(
                serde_json::to_value(&item.brief)?,
                briefing["value"]["brief"]
            );
            assert_eq!(result.finder_proof, contribution);
            assert_eq!(result.witness, witness.db.identity().id());
            assert_eq!(result.finder, finder.db.identity().id());
            assert_eq!(expected.get_or_insert_with(|| result.clone()), result);
            assert!(item.validate(&"0".repeat(64), contribution).is_err());
            assert!(item.validate(&binding, &"1".repeat(64)).is_err());
            let mut affiliated = item.clone();
            affiliated.brief.operators.insert(
                result.witness.clone(),
                item.brief.operators[&result.finder].clone(),
            );
            assert!(affiliated.validate(&binding, contribution).is_err());
            let mut collusion = item.clone();
            collusion.result.authors = vec![result.finder.clone()];
            assert!(collusion.validate(&binding, contribution).is_err());
            if let Some(wallet) = &wallet {
                wallet.write(
                    &format!("farm-{name}.json"),
                    &serde_json::to_value(observation)?,
                )?;
            }
        }
        assert!(
            owner
                .confirm_finding(&p, &bad, &"f".repeat(64), &binding)
                .is_err()
        );
        assert!(attested(&owner).is_err());
        assert!(owner.db.view(&p)?.tasks[&task].accepted.is_none());
        assert_eq!(git(&repo, &["rev-parse", "HEAD"])?, spec.repos[0].revision);
        return Ok(());
    }
    // The first review stopped at the failing guest check. The model was
    // never prompted. Keep recognition for the agent separate from the
    // model's measured decisions and from device-local usage.
    let finder_credit = || -> Result<u64> {
        let dashboard = owner.dashboard(Some(&p))?;
        let personal = &dashboard["experience"][&agents[1]]["personal"];
        assert_eq!(personal["reviews"], 0);
        assert_eq!(personal["accurate"], 0);
        assert_eq!(
            personal["confirmed_rejections"],
            dashboard["metrics"]["confirmed_rejections"]
        );
        assert!(
            dashboard["model_usage"]
                .as_array()
                .unwrap()
                .iter()
                .all(|call| call["agent"] != agents[1])
        );
        personal["confirmed_rejections"]
            .as_u64()
            .context("missing reviewer credit")
    };
    assert_eq!(finder_credit()?, 1);
    let domain = &v.tasks[&task].work.domain;
    assert!(v.review_weight(&agents[1], domain) > 1000);
    owner.verify_witness(&v, &v.candidates[&bad])?;
    let receipt = owner
        .control(Control::Contribution {
            project: p.clone(),
            candidate: bad.clone(),
        })
        .await?;
    for expected in ["found_regression", "reproduced_regression"] {
        assert_eq!(
            receipt["value"]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|a| a["kind"] == expected)
                .count(),
            1
        );
    }
    for _ in 0..3 {
        sync(&owner, witness, &p).await?;
    }
    assert_eq!(
        receipt,
        owner
            .control(Control::Contribution {
                project: p.clone(),
                candidate: bad.clone()
            })
            .await?
    );
    let h = owner.db.decisions(&v, "station0", 800)?;
    ensure!(
        h.iter().any(|i| i.text.contains("station0")),
        "reproduction was not indexed: {h:?}"
    );
    let snapshot = dir.path().join("encrypted");
    owner.db.backup(&snapshot)?;
    let recovered = Store::open(&snapshot, owner.db.identity().clone())?;
    recovered.rebuild(&p)?;
    assert_eq!(digest(&recovered.view(&p)?), digest(&v));
    assert_eq!(
        recovered.get(&p, &record.observation.proof)?,
        owner.db.get(&p, &record.observation.proof)?
    );
    assert!(!recovered.decisions(&v, "station0", 800)?.is_empty());
    println!("Reproduced the blocked query, recovered both proofs and the indexed decision");
    sync(replacement, &owner, &p).await?;
    step(replacement, &p, &task, implement("stable"), true).await?;
    sync(&owner, replacement, &p).await?;
    let good = owner.db.view(&p)?.attempts["stable"]
        .result
        .clone()
        .context("missing correction")?;
    // The replacement built on the original author's draft. That first
    // author is still conflicted and cannot occupy the validation seat.
    assert!(
        owner.db.view(&p)?.candidates[&good]
            .authors
            .contains(&agents[0])
    );
    assert!(
        step(
            &owner,
            &p,
            &task,
            Operation::Validate {
                candidate: good.clone()
            },
            true
        )
        .await
        .is_err()
    );
    sync(witness, &owner, &p).await?;
    volunteers::offer(witness, &p)?;
    witness.pressure(volunteers::reading(700));
    witness.dispatch()?;
    idle(witness).await?;
    assert_eq!(
        witness.db.view(&p)?.candidates[&good].validator,
        Some(witness.db.identity().id())
    );
    witness.end_offer("Completed independent validation")?;
    sync(&owner, witness, &p).await?;
    for reviewer in [finder, other] {
        sync(reviewer, &owner, &p).await?;
        step(
            reviewer,
            &p,
            &task,
            Operation::Review {
                candidate: good.clone(),
            },
            true,
        )
        .await?;
        sync(&owner, reviewer, &p).await?;
    }
    let v = owner.db.view(&p)?;
    let fixed = &v.candidates[&good];
    owner.verify(&v, fixed)?;
    assert_eq!(fixed.gate(v.epoch, &v.spec), Gate::Approved);
    assert!(fixed.authors.contains(&agents[3]));
    assert!(fixed.receipts.is_empty() && !fixed.integrated());
    let report = owner
        .control(Control::Outcome {
            project: p.clone(),
            objective: Some(goal.into()),
            after: None,
        })
        .await?;
    ensure!(
        report["status"] == "verified_proposal"
            && report["deployment"] == "unobserved"
            && report["local_baseline"]["check"] == "p95"
            && report["page_counts"]["attempts"] == 2
            && report["tasks"][0]["results"][0]["verified"] == true
            && report["tasks"][0]["results"][1]["findings"][0]["credited"] == true,
        "incorrect outcome report: {report}"
    );
    assert_eq!(v.reproductions.len(), 1);
    assert_eq!(v.reproductions[&bad].findings[0].id, record.id);
    let mut times = vec![];
    for (f, _) in fixed.findings().filter(|(f, _)| f.check == "p95") {
        let report: Report = serde_json::from_slice(&owner.db.get(&p, &f.proof)?)?;
        times.push(report.stdout.trim().parse::<f64>()?);
    }
    assert!(times.len() == 3 && times.iter().all(|t| *t <= 120.0));
    println!("Two independent approvals, 1000/1000 in order, proposal p95 {times:?} ms");
    let mut moved = v.spec.clone();
    moved.repos[0].revision = "1".repeat(40);
    assert_eq!(fixed.gate(v.epoch, &moved), Gate::Stale);
    assert_eq!(git(&repo, &["rev-parse", "HEAD"])?, spec.repos[0].revision);
    assert_eq!(
        fs::read_to_string(repo.join("search.py"))?,
        "A person's unsaved draft\n"
    );
    assert_eq!(replacement.db.allowance("fixture-included")?.cap_micros, 0);
    sync(other, &owner, &p).await?;
    let raised = other
        .control(Control::ChallengeFinding {
            project: p.clone(),
            record: record.id.clone(),
            reason: "Confirm both reports were produced by the current protected fixture.".into(),
        })
        .await?;
    sync(&owner, other, &p).await?;
    let disputed = owner.db.view(&p)?;
    assert!(attested(&owner).is_err());
    assert!(!disputed.reproductions[&bad].findings[0].credited());
    assert_eq!(finder_credit()?, 0);
    assert_eq!(disputed.review_weight(&agents[1], domain), 1000);
    assert!(owner.db.decisions(&disputed, "station0", 800)?.is_empty());
    assert!(
        !owner
            .db
            .search_notes(&disputed, "station0", 800)?
            .is_empty()
    );
    let resolve = |challenge: &str| Control::ResolveFinding {
        project: p.clone(),
        record: record.id.clone(),
        challenge: challenge.into(),
        uphold: true,
        reason: "The artifact and protected recipe match both independent reports.".into(),
    };
    let case = raised["challenge"].as_str().unwrap();
    let recovery_home = dir.path().join("restart");
    if exchange.is_some() {
        fs::create_dir_all(&recovery_home)?;
        other.db.backup(&recovery_home.join("db"))?;
    }
    assert!(owner.control(resolve("obsolete")).await.is_err());
    assert!(other.control(resolve(case)).await.is_err());
    owner.control(resolve(case)).await?;
    assert!(owner.control(resolve(case)).await.is_err());
    let resolved = owner.db.view(&p)?;
    assert!(resolved.reproductions[&bad].findings[0].credited());
    assert_eq!(finder_credit()?, 1);
    assert_eq!(
        resolved.candidates[&bad].gate(resolved.epoch, &resolved.spec),
        Gate::Rejected
    );
    assert!(!owner.db.decisions(&resolved, "station0", 800)?.is_empty());
    let claim = attested(&owner)?;
    assert_eq!(claim["value"]["brief"], briefing["value"]["brief"]);
    assert_eq!(
        claim["value"]["result"]["tasks"][0]["status"],
        "verified_proposal"
    );
    assert_eq!(
        claim["value"]["result"]["findings"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for sensitive in ["station0", "fixture-included", "search.py", OBJECTIVE] {
        assert!(!claim.to_string().contains(sensitive));
    }
    for (index, rt) in [finder, other, witness].into_iter().enumerate() {
        sync(rt, &owner, &p).await?;
        assert!(rt.attestation(&p, goal, None).is_err());
        let signed = attested(rt)?;
        assert_eq!(signed["value"]["result"], claim["value"]["result"]);
        assert_ne!(signed["signature"], claim["signature"]);
        if let Some(dir) = exchange {
            write(dir, &format!("peer-{index}.json"), &signed)?;
        }
    }
    if let Some(dir) = exchange {
        write(dir, "owner.json", &claim)?;
        ensure!(
            signal(dir, "disconnected").await? == challenge,
            "unexpected outage signal"
        );
        other.peer.as_ref().unwrap().close().await?;
        let restarted = open(&recovery_home, other.db.identity().clone()).await?;
        assert!(
            attested(&restarted).is_err(),
            "backup must still contain the open dispute"
        );
        sync(&restarted, &owner, &p).await?;
        let restored = attested(&restarted)?;
        assert_eq!(restored["value"]["result"], claim["value"]["result"]);
        assert_eq!(
            restarted.db.get(&p, &record.observation.proof)?,
            owner.db.get(&p, &record.observation.proof)?
        );
        let mut s = restarted.settings();
        s.contribution = enabled();
        restarted.configure(s)?;
        let events = restarted.db.record_ids(&p)?;
        restarted
            .control(Control::BenchmarkModel {
                review: false,
                project: p.clone(),
                binding: "local".into(),
            })
            .await?;
        idle(&restarted).await?;
        let d = restarted.dashboard(Some(&p))?;
        let benchmark = &d["bindings"][0]["benchmark"];
        assert!(benchmark["generated"].as_u64().is_some_and(|n| n > 0));
        assert_eq!(
            benchmark["passed"].as_array().unwrap().len()
                + benchmark["failed"].as_array().unwrap().len(),
            4
        );
        assert_eq!(events, restarted.db.record_ids(&p)?);
        assert!(restarted.db.allowances()?.is_empty());
        assert_eq!(attested(&restarted)?, restored);
        write(dir, "restored.json", &restored)?;
        restarted.peer.as_ref().unwrap().close().await?;
        println!(
            "Recovered encrypted review state, synchronized a resolution and calibrated a real CPU model with settlement offline."
        );
    }
    for rt in std::iter::once(&owner).chain(&peers) {
        if exchange.is_some() && Arc::ptr_eq(rt, other) {
            continue;
        }
        rt.peer.as_ref().unwrap().close().await?;
    }
    Ok(())
}
