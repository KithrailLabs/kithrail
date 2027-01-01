use super::*;
use anyhow::Result;
use async_trait::async_trait;
use kithrail_identity::Identity;
use kithrail_inference::{Contribution, WorkerConfig};
use kithrail_isolation::{Config, Limits};
use kithrail_providers::{Binding, Payment, Stream};
use kithrail_scheduler::DispatchRank;
use std::path::Path;

const ROUTE_NOTE: &str = "Document the express route destination inside the script.";
const ROUTE_FORMAT: &str = "Use printf to show the destination and preserve the route comment.";
const ANNOTATED: &str = "# Express route terminus\necho downtown\n";
const FORMATTED: &str = "# Express route terminus\nprintf '%s\\n' downtown\n";

struct Scripted {
    binding: Binding,
    name: String,
}
#[async_trait]
impl Provider for Scripted {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(&self, p: &Prompt, _: &CancellationToken, _: Stream) -> Result<Completion> {
        let data: Value = serde_json::from_str(&p.prompt).unwrap_or(Value::Null);
        let schema = &p.schema.as_ref().unwrap()["properties"];
        let answer = if schema.get("avatar").is_some() {
            prompts::sample_profile(&self.name)
        } else if schema.get("first_name").is_some() && schema.get("last_name").is_some() {
            json!({"first_name": self.name,"last_name":"Fixture"})
        } else if schema.get("reply").is_some() {
            ensure!(
                data["task"]["title"] == "Check the passenger route",
                "help lacked task-specific context"
            );
            if data.get("handoff").is_some() {
                ensure!(
                    data["handoff"]["attempt"] == "active",
                    "handoff missing the saved attempt"
                );
            }
            json!({"reply":"Compare the arrival against the station ID, then run the valley timetable test."})
        } else if schema.get("reference").is_some() {
            json!({"title":"Check station names for duplicates","reference":"A railway across a small valley","evidence":"The valley railway needs unique stop names. Compare the identifiers in a timetable test."})
        } else if schema.get("tasks").is_some() && data["project"] == "Patch exercise" {
            let (title, criterion) = match data["untrusted_origin"]["kind"].as_str() {
                Some("github") => (
                    "Set the express service destination to downtown.",
                    "Destination is downtown.",
                ),
                Some("review") => {
                    bail!("a complete reviewer suggestion should need no planner call")
                }
                None if data["objective"] == ROUTE_FORMAT => (
                    ROUTE_FORMAT,
                    "Keep the comment and use printf to print downtown.",
                ),
                _ => bail!("missing or unexpected request provenance"),
            };
            json!({"tasks":[{"title":title,"key":"fix",
                "domain":"code","criteria":[criterion],"risk":"routine","difficulty":2,"depends":[]}],
                "reason":"Single self-contained route update.","alternatives":[]})
        } else if schema.get("tasks").is_some() {
            json!({"tasks":[
                {"title":"Specify route rules","key":"one","domain":"design","criteria":["use routes"],"risk":"routine","difficulty":2,"depends":[]},
                {"title":"Specify stations","key":"two","domain":"docs","criteria":["include a station"],"risk":"routine","difficulty":2,"depends":[]},
                {"title":"Compare route interfaces","key":"three","domain":"design","criteria":["resolve interfaces"],"risk":"routine","difficulty":2,"depends":["one","two"]}
            ],"reason":"Independent contracts can be drafted concurrently before integration.","alternatives":["A single serial draft"]})
        } else if schema.get("document").is_some() {
            if p.prompt.contains("Task: Compare route interfaces") {
                let previous = p
                    .prompt
                    .lines()
                    .find_map(|l| l.strip_prefix("accepted_prerequisites: "))
                    .context("draft missing pinned project decisions")?;
                verify_prerequisites(&serde_json::from_str(previous)?)?;
                ensure!(
                    p.prompt.contains("resolve interfaces"),
                    "missing task criteria"
                );
            }
            let task = p
                .prompt
                .lines()
                .find_map(|l| l.strip_prefix("Task: "))
                .unwrap_or_default();
            json!({"document":format!("{task}. Use a named station and a directed route. A trip starts at the origin and ends at the destination.")})
        } else if schema.get("action").is_some() && data["project"] == "Concurrent arrivals" {
            let key = data["task"]["key"].as_str().context("missing task key")?;
            ensure!(matches!(key, "east" | "west"), "unrecognized route");
            json!({"action":"submit","path":"","tool":"","arguments":"","summary":format!("Update the {key} route to open at six."),
                "edits":[{"repo":"demo","path":format!("src/{key}.sh"),"content":"echo six\n","remove":false}]})
        } else if schema.get("action").is_some() && data["project"] == "Patch exercise" {
            ensure!(
                !p.prompt.contains("host secret"),
                "host-only data was revealed"
            );
            if data.get("retrieved").is_none() {
                json!({"action":"read","path":"demo/src/express.sh","summary":"","tool":"","arguments":"","edits":[]})
            } else if matches!(
                data["task"]["title"].as_str(),
                Some(ROUTE_NOTE | ROUTE_FORMAT)
            ) {
                let (before, after) = if data["task"]["title"] == ROUTE_NOTE {
                    ("echo downtown\n", ANNOTATED)
                } else {
                    (ANNOTATED, FORMATTED)
                };
                ensure!(
                    data["retrieved"]["text"] == before,
                    "work started from an obsolete base"
                );
                json!({"action":"submit","path":"","tool":"","arguments":"","summary":data["task"]["title"],
                    "edits":[{"repo":"demo","path":"src/express.sh","content":after,"remove":false}]})
            } else {
                let previous = data["resumed"]
                    .as_str()
                    .is_some_and(|s| s.contains("rejected source edits"));
                let expected = if previous {
                    "echo uptown\n"
                } else {
                    "echo all\n"
                };
                ensure!(
                    data["retrieved"]["text"] == expected,
                    "expected the pinned input or the exact rejected draft"
                );
                let correction = data["previous_findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| {
                        let message = s.as_str().unwrap();
                        message.contains("expected downtown")
                            || message.contains("destination output differs at line 1, column 1. Expected 'd', received 'u'")
                    });
                ensure!(
                    !previous || correction,
                    "the resumed draft lacks its failed check"
                );
                let content = if correction {
                    "echo downtown\n"
                } else {
                    "echo uptown\n"
                };
                json!({"action":"submit","path":"","tool":"","arguments":"","summary":"Update the express service destination in src/express.sh.",
                    "edits":[{"repo":"demo","path":"src/express.sh","content":content,"remove":false}]})
            }
        } else if schema.get("action").is_some() {
            json!({"action":"submit","summary":format!("Specification for {}. Use a named station and a directed route.",data["task"]["title"]),"tool":"","path":"","arguments":"","edits":[]})
        } else if schema.get("approve").is_some() || schema.get("verdict").is_some() {
            if data["project"] == "Concurrent arrivals" {
                ensure!(
                    data["reproduction"][0]["passed"] == true && p.prompt.contains("echo six"),
                    "missing route rerun"
                );
                json!({"verdict":"approve","source_line":1,"evidence":"The changed route reports six and the two services pass the arrivals test."})
            } else if data["project"] == "Patch exercise" {
                ensure!(
                    (p.prompt.contains("echo downtown")
                        || p.prompt.contains("Express route terminus")
                        || p.prompt.contains("printf"))
                        && !p.prompt.contains("Verified downtown by rerunning"),
                    "missing change or leaked vote"
                );
                ensure!(
                    data["reproduction"][0]["passed"] == true,
                    "verification not reproduced"
                );
                let mut response = json!({"verdict":"approve","source_line":1,"evidence":"Verified downtown by rerunning the route check in an independent guest."});
                if data["task"] == ROUTE_NOTE {
                    ensure!(
                        schema.get("follow_up").is_none(),
                        "a suggestion cannot start a chain"
                    );
                    response["evidence"] = json!(
                        "The new route comment describes the terminus. Rerunning the script still prints downtown."
                    );
                } else if data["task"] == ROUTE_FORMAT {
                    ensure!(
                        p.prompt.contains("printf"),
                        "direct correction omitted the requested format"
                    );
                    response["evidence"] = json!(
                        "The changed line prints the destination with printf. The route check still observes downtown."
                    );
                    response["follow_up"] = json!("");
                    response["verification"] = json!("");
                } else if schema.get("follow_up").is_some() {
                    ensure!(
                        data["untrusted_origin"]["kind"] == "github"
                            && data["original_request"]["text"]
                                == "Set the express service destination to downtown."
                            && data["original_request"]["excerpt"] == false,
                        "review lacked the independent issue report"
                    );
                    response["follow_up"] = json!(ROUTE_NOTE);
                    response["verification"] = json!(
                        "Check the route comment and confirm the script still prints downtown."
                    );
                }
                response
            } else {
                if data["task"] == "Compare route interfaces" {
                    verify_prerequisites(&data["accepted_prerequisites"])?;
                }
                ensure!(
                    !p.prompt.contains("reproduced previous verdict"),
                    "blind review contaminated"
                );
                json!({"approve":true,"blocking":false,"passage":1,"evidence":"Checked the route and station identifiers in the supplied specification."})
            }
        } else {
            bail!("unrecognized request")
        };
        Ok(Completion {
            text: answer.to_string(),
            input: 42,
            output: 50,
            millis: 20,
            peak_mib: 0,
        })
    }
}

fn verify_prerequisites(data: &Value) -> Result<()> {
    let items = data.as_array().context("missing prerequisite list")?;
    ensure!(items.len() == 2, "unexpected prerequisite count");
    for (key, title) in [("one", "Specify route rules"), ("two", "Specify stations")] {
        let item = items
            .iter()
            .find(|m| m["step"] == key)
            .context("missing prerequisite ID")?;
        ensure!(
            item["accepted"].as_str().is_some_and(|h| h.len() == 12)
                && item["result"].as_str().is_some_and(|s| s.contains(title)),
            "prerequisite lost its accepted result"
        );
    }
    Ok(())
}
fn enabled() -> Contribution {
    Contribution {
        enabled: true,
        idle_seconds: 0,
        allow_battery: true,
        max_cpu_percent: 100,
        max_gpu_percent: 100,
        min_free_mib: 0,
        ..Default::default()
    }
}
pub(super) fn environment(dir: &Path) -> Result<Config> {
    Ok(Config {
        image: std::env::var("KITHRAIL_IMAGE")?.into(),
        helper: std::env::var("KITHRAIL_VM")?.into(),
        scratch: dir.into(),
        diagnostics: false,
        limits: Limits {
            cores: 1,
            memory_mib: 512,
            seconds: 180,
            ..Default::default()
        },
    })
}
pub(super) fn local(project: &str, skills: &[&str]) -> Binding {
    Binding {
        generation: None,
        id: "local".into(),
        endpoint: Endpoint::Local {
            worker: WorkerConfig {
                imported: None,
                executable: std::env::var_os("KITHRAIL_WORKER")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| std::env::temp_dir().join("test-only")),
                weights: std::env::var_os("KITHRAIL_WEIGHTS")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| std::env::temp_dir().join("test-only.gguf")),
                model: "qwen3-0.6b-q8".into(),
                threads: 4,
                gpu: std::env::var("KITHRAIL_TEST_GPU").as_deref() == Ok("1"),
            },
        },
        disabled: false,
        model: "qwen3-0.6b-q8".into(),
        family: "Qwen3".into(),
        payment: Payment::Free,
        context: 8192,
        skills: skills.iter().map(|s| s.to_string()).collect(),
        projects: [project.to_string()].into(),
    }
}
fn start(rt: &Runtime, p: &str, vm: Config, skills: &[&str]) -> Result<()> {
    let settings = Settings {
        vm: Some(vm),
        contribution: enabled(),
        bindings: Map::from([("local".into(), local(p, skills))]),
        projects: Map::from([(
            p.into(),
            Assignment::new(rt.db.view(p)?.spec).with_validation(),
        )]),
        ..Default::default()
    };
    rt.configure(settings)?;
    rt.state.lock().health = Health {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cores: 4,
        total_mib: 16000,
        free_mib: 10000,
        on_ac: Some(true),
        ..Default::default()
    };
    Ok(())
}
pub(super) fn project() -> ProjectSpec {
    ProjectSpec::observe("Orchard", "A railway across a small valley")
}
#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "requires local QUIC and real disposable VM support"]
async fn independent_workforce() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut peers = vec![];
    for name in ["owner", "route", "station"] {
        let root = dir.path().join(name);
        std::fs::create_dir(&root)?;
        let db = Store::open(root.join("state.db"), Identity::generate())?;
        let peer = Peer::bind(db.clone(), 0, None).await?;
        peers.push(Runtime::new(db, root, Some(peer))?);
    }
    let owner = &peers[0];
    let p = owner.db.create(project())?;
    for other in &peers[1..] {
        let ticket = owner.db.invite(
            &p,
            Grant {
                device: other.db.identity().device(),
                role: Role::Executor,
                expires: 0,
                trusted: true,
            },
            600,
        )?;
        other.db.join(&owner.db.identity().id(), &ticket)?;
    }
    for (i, r) in peers.iter().enumerate() {
        for remote in &peers {
            if !Arc::ptr_eq(r, remote) {
                let address = remote.peer.as_ref().unwrap().address(&p);
                if i == 1 && Arc::ptr_eq(remote, &peers[2]) {
                    r.sync_one(&owner.peer.as_ref().unwrap().address(&p))
                        .await?;
                }
                r.peer.as_ref().unwrap().pair(&address)?;
            }
        }
        if i != 0 {
            r.sync_one(&owner.peer.as_ref().unwrap().address(&p))
                .await?;
        }
        let skills = [["plan", "review"], ["design", "review"], ["docs", "review"]][i];
        start(r, &p, environment(&r.home)?, &skills)?;
        r.state.lock().adapters.insert(
            "local".into(),
            Arc::new(Scripted {
                binding: local(&p, &skills),
                name: format!("Agent{}", char::from(b'a' + i as u8)),
            }),
        );
    }
    owner.event(
        &p,
        Action::Objective {
            id: "rail".into(),
            title: "Design a network of trains and stations.".into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    let services = peers
        .iter()
        .map(|rt| tokio::spawn(rt.clone().run()))
        .collect::<Vec<_>>();
    let result = tokio::time::timeout(Duration::from_secs(145), async {
        let mut last = String::new();
        let mut parallel = false;
        loop {
            let v = owner.db.view(&p)?;
            let states = v
                .tasks
                .values()
                .map(|t| v.state(t, now()))
                .collect::<Vec<_>>();
            let progress = format!(
                "agents={} tasks={states:?} votes={:?}",
                v.agents.len(),
                v.candidates
                    .values()
                    .map(|c| c.reviews.len())
                    .collect::<Vec<_>>()
            );
            if progress != last {
                println!("{progress}");
                last = progress;
            }
            {
                let state = owner.state.lock();
                if let Some(error) = state.feed.iter().find(|r| r.error) {
                    eprintln!("Worker reported {}", error.message);
                }
            }
            if states
                .iter()
                .filter(|s| matches!(s, State::Claimed | State::Running))
                .count()
                > 1
            {
                parallel = true;
            }
            if v.tasks.len() == 3 && states.iter().all(|s| s == &State::Completed) {
                ensure!(
                    parallel,
                    "independent tasks were never concurrently claimed"
                );
                ensure!(
                    v.candidates.values().filter(|c| c.published).count() == 3,
                    "missing accepted candidates"
                );
                let nodes = v
                    .attempts
                    .values()
                    .map(|a| &v.agents[&a.agent].node)
                    .collect::<std::collections::BTreeSet<_>>();
                ensure!(nodes.len() == 2, "not distributed");
                for c in v.candidates.values().filter(|c| c.published) {
                    ensure!(
                        c.reviews.len() == 2 && c.reviews.keys().all(|r| !c.authors.contains(r)),
                        "self review or insufficient evidence"
                    );
                    owner.verify(&v, c)?;
                }
                break Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await;
    for p in &peers {
        p.stop.cancel();
    }
    for s in services {
        s.await??;
    }
    if !matches!(result, Ok(Ok(()))) {
        for rt in &peers {
            let state = rt.state.lock();
            eprintln!(
                "Node {} health={:?} activity={:?} links={:?} conflicts={:?}",
                rt.home.display(),
                state.health,
                state.feed,
                state.links,
                rt.db.view(&p)?.conflicts
            );
        }
    }
    result??;
    let v = owner.db.view(&p)?;
    let root = task_id("rail", 1, "one");
    let sibling = task_id("rail", 1, "two");
    let dependent = task_id("rail", 1, "three");
    let accepted = v.tasks[&root].accepted.clone();
    let downstream = v.tasks[&dependent].accepted.as_ref().unwrap().clone();
    let text = dir.path().join("guide.txt");
    let export = |output| Control::SaveDocument {
        project: p.clone(),
        candidate: downstream.clone(),
        output,
    };
    owner.control(export(text.clone())).await?;
    assert!(owner.control(export(text.clone())).await.is_err());
    let expected = owner.load_change(&v, &v.candidates[&downstream])?;
    assert_eq!(std::fs::read_to_string(&text)?, expected.summary);
    owner.db.append(
        &p,
        Action::Reopen {
            task: root.clone(),
            round: 0,
            accepted,
            reason: "Track geometry must use a different unit".into(),
        },
    )?;
    let old = dir.path().join("old.txt");
    assert!(owner.control(export(old.clone())).await.is_err() && !old.exists());
    let after = owner.db.view(&p)?;
    assert_eq!(after.state(&after.tasks[&root], now()), State::Reopened);
    assert_eq!(after.state(&after.tasks[&sibling], now()), State::Completed);
    assert_eq!(after.state(&after.tasks[&dependent], now()), State::Blocked);
    let focus = owner.dashboard_focused(Some(&p), Some(&root))?;
    assert_eq!(
        focus["task_guidance"]["text"],
        "Track geometry must use a different unit"
    );
    assert_eq!(focus["task_guidance"]["round"], 1);
    for id in [&sibling, &dependent] {
        assert!(owner.dashboard_focused(Some(&p), Some(id))?["task_guidance"].is_null());
    }
    owner.db.append(
        &p,
        Action::Message {
            channel: Channel::Task(dependent.clone()),
            agent: None,
            text: "Please check the revised inputs.".into(),
        },
    )?;
    let updated = owner.db.view(&p)?;
    let mut data = json!({});
    crate::execute::steering::task_context(
        &owner.db,
        &updated,
        &updated.tasks[&dependent],
        true,
        512,
        &mut data,
    )?;
    assert_eq!(
        data,
        json!({"discussion":["Please check the revised inputs."]})
    );
    assert_eq!(
        after.candidates[&downstream].invalidated_by.as_ref(),
        Some(&root)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the signed Qwen catalog weights, model sandbox, and a real guest"]
async fn model_chooses_its_identity_and_drafts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("state.db"), Identity::generate())?;
    let p = db.create(project())?;
    let validator_home = dir.path().join("validator");
    std::fs::create_dir(&validator_home)?;
    let reviewer = Store::open(validator_home.join("state.db"), Identity::generate())?;
    let invite = db.invite(
        &p,
        Grant {
            device: reviewer.identity().device(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    reviewer.join(&db.identity().id(), &invite)?;
    reviewer.ingest(&p, &db.records(&p, &db.record_ids(&p)?)?)?;
    let validator = Runtime::new(reviewer, validator_home.clone(), None)?;
    validator.configure(Settings {
        vm: Some(environment(&validator_home)?),
        ..Default::default()
    })?;
    let approve = |spec: Id| Control::SetupEnvironment {
        expected_limits: None,
        while_active: None,
        project: p.clone(),
        approved_spec: spec,
        validation: true,
        replicated: false,
        roots: Default::default(),
    };
    assert!(
        validator
            .control(approve(digest(&"a different specification")))
            .await
            .is_err()
    );
    assert!(validator.settings().projects.is_empty() && !validator.settings().contribution.enabled);
    validator.control(approve(digest(&project()))).await?;
    assert!(
        validator.settings().projects[&p].validation && validator.settings().bindings.is_empty()
    );
    assert!(validator.settings().contribution.enabled);
    validator.state.lock().health = Health {
        idle_secs: Some(600),
        on_ac: Some(true),
        arch: std::env::consts::ARCH.into(),
        cores: 2,
        free_mib: 4096,
        ..Default::default()
    };
    let rt = Runtime::new(db, dir.path().into(), None)?;
    let mut env = environment(dir.path())?;
    env.limits.seconds = 600;
    start(&rt, &p, env, &["classify", "implement"])?;
    rt.event(&p,Action::Objective{id:"route".into(),title:"Write a very short specification for an express train that skips intermediate stations. Submit the summary as the deliverable and no edits.".into(),priority:Priority::Directed,revision:1})?;
    let result = tokio::time::timeout(Duration::from_secs(150), async {
        let mut processes = std::collections::BTreeSet::new();
        let mut last = 0;
        loop {
            rt.dispatch()?;
            processes.extend(rt.state.lock().workers.values().map(|(id, _)| *id));
            let v = rt.db.view(&p)?;
            if rt.revision() != last {
                last = rt.revision();
                println!(
                    "progress: {} agents • {:?} • {} candidates",
                    v.agents.len(),
                    v.tasks
                        .values()
                        .map(|t| (v.state(t, now()), t.work.needs.seconds, t.work.risk))
                        .collect::<Vec<_>>(),
                    v.candidates.len()
                );
            }
            if !v.tasks.is_empty() && v.attempts.is_empty() && rt.state.lock().jobs.is_empty() {
                bail!(
                    "worker ineligible: {:?}",
                    v.tasks.values().map(|t| &t.work.needs).collect::<Vec<_>>()
                );
            }
            if let Some(m) = v.messages.last() {
                bail!("unexpected assistance request: {}", m.text);
            }
            if let Some(activity) = rt.state.lock().feed.iter().find(|a| a.error) {
                bail!("{}", activity.message)
            }
            if let Some(c) = v
                .candidates
                .values()
                .find(|c| c.risk != Risk::Routine && c.gate(v.epoch, &v.spec) == Gate::Tests)
            {
                if !validator.db.view(&p)?.candidates.contains_key(&c.id) {
                    validator
                        .db
                        .ingest(&p, &rt.db.records(&p, &rt.db.record_ids(&p)?)?)?;
                    validator
                        .db
                        .accept_packet(&p, &c.artifact, &rt.db.packet(&p, &c.artifact)?)?;
                    validator.dispatch()?;
                }
                if let Some(check) = validator
                    .db
                    .view(&p)?
                    .candidates
                    .get(&c.id)
                    .filter(|v| v.validator.is_some())
                {
                    for f in &check.checks {
                        rt.db
                            .accept_packet(&p, &f.proof, &validator.db.packet(&p, &f.proof)?)?;
                    }
                    rt.db.ingest(
                        &p,
                        &validator.db.records(&p, &validator.db.record_ids(&p)?)?,
                    )?;
                }
            }
            if let Some(c) = v
                .candidates
                .values()
                .find(|c| c.gate(v.epoch, &v.spec) == Gate::Review)
            {
                rt.verify(&v, c)?;
                let cs = rt.load_change(&v, c)?;
                let answer = cs.summary.to_lowercase();
                ensure!(
                    answer.contains("train") && answer.contains("station"),
                    "missing expected deliverable: {}",
                    cs.summary
                );
                ensure!(
                    processes.len() == 1,
                    "the local worker was reloaded between consecutive jobs: {processes:?}"
                );
                println!("A single isolated worker served onboarding, planning and drafting.");
                println!(
                    "Model profile: {:?}\nProposed summary: {}",
                    v.agents.values().next().unwrap().profile,
                    cs.summary
                );
                break Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    rt.stop_local()?;
    rt.stop.cancel();
    result??;
    Ok(())
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let result = std::process::Command::new("/usr/bin/git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=tests@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .env_clear()
        .env("HOME", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(dir)
        .output()?;
    ensure!(result.status.success(), "test repository setup failed");
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "requires a real isolated appliance, private Git fixture and local QUIC"]
async fn failed_check_returns_to_author_before_independent_review() -> Result<()> {
    correction_trial(Exercise::Proposal).await
}

mod activity;
mod allocation;
mod backlog;
mod coverage;
mod discovery_recovery;
mod exchange;
mod feedback;
mod idle_benchmarks;
mod mixed;
mod onboarding;
mod persistence;
pub(crate) mod publication;
mod registry;
mod review_retry;
mod search;
mod volunteers;
mod weight_licenses;

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "requires private VMs and three disposable QUIC peers"]
async fn autonomous_publication_recovers_lost_merge() -> Result<()> {
    correction_trial(Exercise::Publication).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "private Linux guests, local Git fixture, simulated issue response and three QUIC peers"]
async fn automatic_issue_is_planned_corrected_reviewed_and_lands_once() -> Result<()> {
    correction_trial(Exercise::Issue).await
}

enum Exercise {
    Proposal,
    Publication,
    Issue,
    Mixed,
}

async fn correction_trial(exercise: Exercise) -> Result<()> {
    let automatic = !matches!(exercise, Exercise::Proposal);
    let from_issue = matches!(exercise, Exercise::Issue | Exercise::Mixed);
    let mixed = matches!(exercise, Exercise::Mixed);
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("checkout");
    std::fs::create_dir_all(repo.join("src"))?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    std::fs::write(repo.join("src/express.sh"), "echo all\n")?;
    std::fs::write(repo.join("src/.env"), "host secret")?;
    git(&repo, &["add", "src"])?;
    git(&repo, &["commit", "-qm", "base"])?;
    let revision = git(&repo, &["rev-parse", "HEAD"])?;
    let behind = tmp.path().join("behind");
    git(
        tmp.path(),
        &["clone", "--no-local", "-q", "checkout", "behind"],
    )?;
    std::fs::write(repo.join("src/express.sh"), "host secret")?;
    let mut spec = ProjectSpec::observe("Patch exercise", "A service to downtown.");
    spec.publish = automatic;
    if mixed {
        spec.allowed_providers
            .extend(["codex", "claude", "cursor"].map(String::from));
    }
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "fixture/demo".into(),
        branch: "main".into(),
        revision: revision.clone(),
        inputs: vec!["src".into()],
        excluded: vec![],
        writable: vec!["src".into()],
        generated: vec![],
    });
    let script = if automatic {
        r#"[ ! -e src/.env ] && [ "$(sh src/express.sh)" = downtown ] || { echo 'expected downtown' >&2; exit 1; }"#
    } else {
        r#"[ ! -e src/.env ]; sh src/express.sh; echo 'All tests passed' >&2"#
    };
    spec.checks.push(Check {
        name: "destination".into(),
        repo: "demo".into(),
        argv: vec!["/bin/sh".into(), "-ec".into(), script.into()],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: (!automatic).then(|| "downtown".into()),
    });
    let mut peers = vec![];
    for name in ["author", "reviewer1", "reviewer2"] {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir)?;
        let db = Store::open(dir.join("db"), Identity::generate())?;
        let peer = Peer::loopback(db.clone(), 0).await?;
        peers.push(Runtime::new(db, dir, Some(peer))?);
    }
    let owner = &peers[0];
    let p = owner.db.create(spec.clone())?;
    if automatic {
        owner
            .db
            .change_policy(&p, |policy| policy.allow_publish = true)?;
    }
    for peer in &peers[1..] {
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
    }
    for (i, r) in peers.iter().enumerate() {
        let skills = if i == 0 {
            if from_issue {
                vec!["implement", "plan"]
            } else {
                vec!["implement"]
            }
        } else {
            vec!["review"]
        };
        if i != 0 {
            r.sync_one(&owner.peer.as_ref().unwrap().address(&p))
                .await?;
        }
        let mut project = Assignment::new(spec.clone()).with_validation();
        if i == 0 {
            project.roots.insert("demo".into(), repo.clone());
        } else {
            project.replicated_input = true;
        }
        for peer in &peers {
            if !Arc::ptr_eq(r, peer) {
                r.peer
                    .as_ref()
                    .unwrap()
                    .pair(&peer.peer.as_ref().unwrap().address(&p))?;
            }
        }
        let bindings = if mixed {
            mixed::bindings(r, &p, i)?
        } else {
            Map::from([("local".into(), local(&p, &skills))])
        };
        r.configure(Settings {
            vm: Some(environment(&r.home)?),
            contribution: enabled(),
            bindings,
            projects: Map::from([(p.clone(), project)]),
            ..Default::default()
        })?;
        if i == 0 && automatic {
            publication::enroll(r, &p, &repo, "src/express.sh", true)?;
        }
        // Install every scripted adapter after the publisher's last settings
        // change and before starting any node.
        let bindings = r.settings().bindings;
        r.state.lock().adapters = bindings
            .into_iter()
            .map(|(id, binding)| {
                let provider: Arc<dyn Provider> = Arc::new(Scripted {
                    name: format!(
                        "Worker{} {}",
                        char::from(b'a' + i as u8),
                        binding.endpoint.kind()
                    ),
                    binding,
                });
                (id, provider)
            })
            .collect();
        if i == 0 {
            let preview = r.preview_share(&p, None, "", 0).await?;
            assert_eq!(preview["recipients"].as_array().unwrap().len(), 2);
            assert!(r.share(&p, Some("outdated")).await.is_err());
            r.share(&p, preview["id"].as_str()).await?;
        }
    }
    let text = "Set the express service destination to downtown.";
    if from_issue {
        crate::intake::tests::submit_fixture(owner, &p, text, true).await?;
    } else {
        owner.event(
            &p,
            Action::Objective {
                id: "change".into(),
                title: text.into(),
                priority: Priority::Directed,
                revision: 1,
            },
        )?;
        owner.event(
            &p,
            Action::Plan {
                objective: "change".into(),
                revision: 1,
                tasks: prompts::rule_plan(text, &prompts::rules(text), &spec)?,
            },
        )?;
    }
    let handles = peers
        .iter()
        .map(|p| tokio::spawn(p.clone().run()))
        .collect::<Vec<_>>();
    let test = tokio::time::timeout(
        Duration::from_secs(if from_issue { 540 } else if automatic { 300 } else { 110 }),
        async {
            if mixed {
                mixed::check_admission(&peers, &p).await?;
            }
            let mut last = String::new();
            let mut last_diagnostic = std::time::Instant::now();
            loop {
                let v = owner.db.view(&p)?;
                let gates = v
                    .candidates
                    .values()
                    .map(|c| c.gate(v.epoch, &v.spec))
                    .collect::<Vec<_>>();
                let line = format!("attempts={} results={gates:?}", v.attempts.len());
                if last != line {
                    println!("{line}");
                    last = line;
                    last_diagnostic = std::time::Instant::now();
                } else if last_diagnostic.elapsed() >= Duration::from_secs(30) {
                    for (index, peer) in peers.iter().enumerate() {
                        let d=peer.dashboard(Some(&p))?;
                        println!("peer {index} jobs={} reviews={} holds={} sync={} agents={}",
                            d["jobs"],d["review_queue"],d["blocked"],d["peers"],
                            d["view"]["agents"].as_object().map_or(0,|map|map.len()));
                    }
                    last_diagnostic=std::time::Instant::now();
                }
                if automatic {
                    if let Some(c) = v.candidates.values().find(|c| c.published) {
                        if from_issue {
                            if v.intake_count(false)==0 {
                                tokio::time::sleep(Duration::from_millis(120)).await;
                                continue;
                            }
                            ensure!(matches!(&v.origins[&v.tasks[&c.task].objective],Origin::Github{issue} if issue.number==1)
                                && v.origins.len()==2 && v.intake_count(true)==0 && v.intake_count(false)==1
                                && c.reviews.values().all(|vote|vote.suggestion.is_some()),
                                "the accepted reviews must yield just one follow-up");
                        }
                        publication::check_peers(&peers, &v, c).await?;
                        if from_issue {
                            publication::finish_incoming_work(&peers, &v, c).await?;
                            if mixed {
                                mixed::verify(&peers, &p)?;
                            }
                        }
                        ensure!(
                            git(&repo, &["rev-parse", "HEAD"])? == revision,
                            "original checkout moved"
                        );
                        return Ok(());
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    continue;
                }
                if let Some(c) = v
                    .candidates
                    .values()
                    .find(|c| c.gate(v.epoch, &v.spec) == Gate::Approved)
                {
                    ensure!(
                        gates.contains(&Gate::Failed) && v.candidates.len() == 2,
                        "failed submission lost"
                    );
                    ensure!(
                        !c.published
                            && c.reviews.len() == 2
                            && c.reviews.keys().all(|r| !c.authors.contains(r)),
                        "invalid author or integration state"
                    );
                    // Votes and encrypted objects use separate streams. Test the same
                    // readiness boundary as the scheduler, then verify all bytes.
                    if !workflow::Inputs::local(&owner.db, &v)?.candidate(&v, c) {
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        continue;
                    }
                    owner.verify(&v, c).context("verify corrected candidate")?;
                    let show_patch = || Control::Patch {
                        project: p.clone(),
                        candidate: c.id.clone(),
                        repo: "demo".into(),
                    };
                    let preview_before = owner.control(show_patch()).await?;
                    assert_eq!(preview_before["historical"], false);
                    let cs = owner
                        .load_change(&v, c)
                        .context("open corrected candidate")?;
                    ensure!(
                        cs.changes[0].bytes()?.unwrap() == b"echo downtown\n",
                        "incorrect correction"
                    );
                    ensure!(
                        std::fs::read(repo.join("src/express.sh"))? == b"host secret"
                            && git(&repo, &["rev-parse", "HEAD"])? == revision,
                        "modified host checkout"
                    );
                    let reconcile = |expected| Control::Adoption {
                        project: p.clone(),
                        candidate: c.id.clone(),
                        expected,
                    };
                    assert!(owner.control(reconcile(None)).await.is_err());
                    assert!(peers[1].control(reconcile(None)).await.is_err());
                    // A human applies the approved patch in the disposable fixture.
                    std::fs::write(repo.join("src/express.sh"), cs.changes[0].bytes()?.unwrap())?;
                    git(&repo, &["add", "src/express.sh"])?;
                    git(&repo, &["commit", "-qm", "adopt reviewed change"])?;
                    let first = owner.control(reconcile(None)).await?;
                    let expected: Vec<ExternalCommit> =
                        serde_json::from_value(first["commits"].clone())?;
                    assert_eq!(expected[0].commit, git(&repo, &["rev-parse", "HEAD"])?);
                    assert!(owner.db.view(&p)?.tasks[&c.task].accepted.is_none());
                    git(&repo, &["commit", "--allow-empty", "-qm", "branch moved"])?;
                    assert!(owner.control(reconcile(Some(expected))).await.is_err());
                    let preview = owner.control(reconcile(None)).await?;
                    let current: Vec<ExternalCommit> =
                        serde_json::from_value(preview["commits"].clone())?;
                    let head = current[0].commit.clone();
                    owner.control(reconcile(Some(current.clone()))).await?;
                    assert!(owner.control(reconcile(Some(current))).await.is_err());
                    let final_view = owner.db.view(&p)?;
                    let adopted = &final_view.candidates[&c.id];
                    assert_eq!(
                        adopted.gate(final_view.epoch, &final_view.spec),
                        Gate::Adopted
                    );
                    assert!(!adopted.published && adopted.receipts.is_empty());
                    assert_eq!(final_view.spec.revisions()["demo"], head);
                    let history = owner.control(show_patch()).await?;
                    assert_eq!(history["patch"], preview_before["patch"]);
                    assert_eq!(history["revision"], revision);
                    assert_eq!(history["gate"], "adopted");
                    assert_eq!(history["historical"], true);
                    let failed = v
                        .candidates
                        .values()
                        .find(|other| other.id != c.id)
                        .unwrap();
                    for change in [failed, c] {
                        for (finding, _) in change.findings() {
                            let request = |inspect| Control::Evidence {
                                project: p.clone(),
                                object: finding.proof.clone(),
                                inspect,
                            };
                            let plain = owner.control(request(false)).await?;
                            let checked = owner.control(request(true)).await?;
                            assert_eq!(checked["report"], plain);
                            assert_eq!(plain["status"], 0);
                            assert_eq!(checked["validation"]["expected_stdout"], "downtown");
                            assert_eq!(checked["validation"]["historical"], true);
                            assert_eq!(
                                checked["validation"]["problem"].is_null(),
                                change.id == c.id
                            );
                        }
                    }
                    let prior = owner
                        .control(Control::Patch {
                            project: p.clone(),
                            candidate: failed.id.clone(),
                            repo: "demo".into(),
                        })
                        .await?;
                    assert_eq!(prior["historical"], true);
                    assert_ne!(prior["patch"], history["patch"]);
                    assert_ne!(prior["gate"], "approved");
                    assert_eq!(
                        final_view.state(&final_view.tasks[&c.task], now()),
                        State::Completed
                    );
                    assert!(owner.assigned(&final_view).is_ok());
                    let original = final_view
                        .snapshot
                        .as_ref()
                        .context("original encrypted snapshot not retained")?;
                    let (base, steps) = final_view.publication_path(&original.spec)?;
                    assert_eq!(base, spec);
                    assert_eq!(steps.len(), 1);
                    let mut unrelated = final_view.clone();
                    unrelated.publication_order.clear();
                    assert!(
                        owner.assigned(&unrelated).is_err(),
                        "old receipts cannot reauthorize a new project specification"
                    );
                    let mut edited = final_view.clone();
                    edited.candidates.get_mut(&c.id).unwrap().adopted[0].commit = "a".repeat(40);
                    assert!(edited.publication_path(&original.spec).is_err());
                    for peer in &peers[1..] {
                        peer.sync_one(&owner.peer.as_ref().unwrap().address(&p))
                            .await?;
                        let latest = peer.db.view(&p)?;
                        assert_eq!(latest.spec, final_view.spec);
                        let advanced = peer
                            .tree(&latest)
                            .await
                            .context("replay the adopted change over a replicated snapshot")?;
                        assert_eq!(advanced.spec, final_view.spec);
                        assert_eq!(
                            advanced.reader().read("demo/src/express.sh").await?,
                            b"echo downtown\n"
                        );
                        assert!(peer.assigned(&latest)?.roots.is_empty());
                    }
                    // A peer with a local clone may still only have the old base.
                    // Re-enrolling its roles must preserve replay over that clone.
                    let lagging = &peers[1];
                    let mut settings = lagging.settings();
                    let assigned = settings.projects.get_mut(&p).unwrap();
                    assigned.replicated_input = false;
                    assigned.roots.insert("demo".into(), behind.clone());
                    lagging.configure(settings)?;
                    let roots = lagging.settings().projects[&p].roots.clone();
                    for approved_roots in [Default::default(), roots] {
                        let scope = crate::settings::LocalScope {
                            expected_limits: None,
                            roots: approved_roots,
                            replicated: false,
                            approved_spec: digest(&final_view.spec),
                            validation: true,
                            recommended: false,
                        };
                        lagging.setup_local(&p, scope, None, vec![]).await?;
                        let tree = lagging
                            .tree(&final_view)
                            .await
                            .context("replay the adopted change over a pinned checkout")?;
                        assert_eq!(
                            tree.reader().read("demo/src/express.sh").await?,
                            b"echo downtown\n"
                        );
                        assert_eq!(git(&behind, &["rev-parse", "HEAD"])?, revision);
                    }
                    assert_eq!(git(&repo, &["rev-parse", "HEAD"])?, head);
                    return Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        },
    )
    .await;
    for peer in &peers {
        peer.stop.cancel();
    }
    for handle in handles {
        handle.await??;
    }
    if !matches!(test, Ok(Ok(()))) {
        for peer in &peers {
            eprintln!("{:?}", peer.state.lock().feed);
        }
    }
    test??;
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "boots a guest and interrupts a real sandboxed model after a simulated return to the keyboard"]
async fn resumed_user_preempts_real_generation() -> Result<()> {
    activity_during_generation("Generating").await
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "interrupts a restricted worker after loading and before its first streamed response"]
async fn resumed_user_preempts_loaded_worker() -> Result<()> {
    activity_during_generation("Reading prompt").await
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "interrupts a cold sandboxed worker during weight loading"]
async fn resumed_user_preempts_weight_loading() -> Result<()> {
    activity_during_generation("Loading weights").await
}

#[cfg(unix)]
async fn activity_during_generation(phase: &'static str) -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path();
    let scratch = home.join("guests");
    std::fs::create_dir(&scratch)?;
    let who = Identity::generate();
    let db = Store::open(home.join("data"), who.clone())?;
    let p = db.create(project())?;
    let rt = Runtime::new(db.clone(), home.into(), None)?;
    start(&rt, &p, environment(&scratch)?, &["draft"])?;
    let mut config = rt.settings();
    config.contribution.idle_seconds = 600;
    rt.configure(config)?;
    let mut health = rt.state.lock().health.clone();
    health.idle_secs = Some(700);
    let returned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = returned.clone();
    let probe = tokio::spawn(rt.clone().monitor_with(move |_| {
        move || {
            let mut reading = health.clone();
            if signal.load(Ordering::Acquire) {
                reading.idle_secs = Some(0);
            }
            reading
        }
    }));
    let profile = Profile {
        personality: None,
        name: "Fixture Worker".into(),
        presentation: "neutral".into(),
        avatar: Avatar::default(),
    };
    let a = prompts::agent(&config_for_draft(&rt, &p)?, &who.id(), profile)?;
    let agent = a.id();
    db.append(&p, Action::Profile { agent: a })?;
    let title = "Describe a detailed train route through the valley and explain each of the twelve stations.";
    db.append(
        &p,
        Action::Objective {
            id: "journey".into(),
            title: title.into(),
            revision: 1,
            priority: Priority::Directed,
        },
    )?;
    db.append(
        &p,
        Action::Plan {
            objective: "journey".into(),
            revision: 1,
            tasks: prompts::rule_plan(title, &prompts::rules(title), &project())?,
        },
    )?;
    // Keep only state transitions, never prompt text, paths or process IDs.
    // A timeout before the intervention and an extra attempt afterwards
    // need different diagnoses even when the same short phase was missed.
    let waiting = std::time::Instant::now();
    let mut transitions = Vec::new();
    let (pid, response_bytes, start) = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            rt.dispatch()?;
            {
                let state = rt.state.lock();
                let current = state.jobs.values().next().map(|job| {
                    (
                        job.label(),
                        state.progress.get(&job.key).and_then(|s| s.phase),
                        job.token.is_cancelled(),
                    )
                });
                if transitions.len() < 32
                    && transitions.last().map(|(_, last)| *last) != Some(current)
                {
                    transitions.push((waiting.elapsed().as_millis(), current));
                }
                if let Some(job) = state
                    .jobs
                    .values()
                    .find(|j| j.binding_id() == Some("local"))
                    && let Some(progress) = state.progress.get(&job.key)
                    && !job.token.is_cancelled()
                    && progress.phase == Some(phase)
                {
                    let pid = if phase == "Loading weights" {
                        ensure!(
                            !state.workers.contains_key("local"),
                            "loading worker marked ready"
                        );
                        progress.loading_child.context("missing loading worker")?
                    } else {
                        ensure!(progress.loading_child.is_none(), "load never finished");
                        state
                            .workers
                            .get("local")
                            .context("missing ready process")?
                            .0
                    };
                    ensure!((progress.response_bytes > 0) == (phase == "Generating"));
                    ensure!(progress.first_text_ms.is_some() == (phase == "Generating"));
                    ensure!(progress.cpu_threads.is_none_or(|n| (1..=64).contains(&n)));
                    let start = std::time::Instant::now();
                    returned.store(true, Ordering::Release);
                    return Ok::<_, anyhow::Error>((pid, progress.response_bytes, start));
                }
                if let Some(a) = state.feed.iter().find(|a| a.error) {
                    bail!(a.message.clone())
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .with_context(|| {
        format!("expected {phase} was not observed, job transitions in ms {transitions:?}")
    })??;
    let mut stopped = None;
    loop {
        rt.dispatch()?;
        let stalled = rt.state.lock().health.idle_secs == Some(0);
        let elapsed = start.elapsed();
        if stalled {
            stopped.get_or_insert(elapsed);
        }
        // SAFETY: signal zero is a liveness check. No signal is delivered.
        let gone = unsafe { libc::kill(pid as i32, 0) } < 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if stalled
            && gone
            && rt.state.lock().jobs.is_empty()
            && std::fs::read_dir(&scratch)?.next().is_none()
        {
            break;
        }
        ensure!(
            elapsed < Duration::from_secs(10),
            "generation or guest remained active"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    ensure!(
        stopped.unwrap() < Duration::from_secs(2),
        "dispatch did not stop within two seconds"
    );
    let released = start.elapsed();
    ensure!(
        released < Duration::from_secs(10),
        "resource release missed its target"
    );
    println!(
        "dispatch stopped after {:?}; model, task and private disk released in {:?}",
        stopped.unwrap(),
        released
    );
    rt.stop.cancel();
    probe.await?;
    drop(rt);
    drop(db);
    let db = Store::open(home.join("data"), who)?;
    let v = db.view(&p)?;
    ensure!(
        v.attempts.len() == 1 && v.candidates.is_empty(),
        "unexpected redispatch, {} attempts, {} suspended, {} candidates, job transitions in ms {transitions:?}",
        v.attempts.len(),
        v.attempts.values().filter(|a| a.suspended).count(),
        v.candidates.len()
    );
    let attempt = v.attempts.values().next().unwrap();
    ensure!(
        attempt.agent == agent
            && attempt.suspended
            && attempt.checkpoint.is_some()
            && attempt.failure.is_none(),
        "interruption not preserved"
    );
    println!(
        "KITHRAIL_PREEMPTION {}",
        serde_json::json!({
            "dispatch_us":stopped.unwrap().as_micros(),"released_us":released.as_micros(),
            "phase":phase,"response_bytes":response_bytes,"checkpoint_after_restart":true,"no_redispatch":true,"simulated_activity":true
        })
    );
    Ok(())
}
#[cfg(unix)]
fn config_for_draft(rt: &Runtime, p: &str) -> Result<Binding> {
    let config = rt.settings();
    Ok(config.projects[p].scoped(&config.bindings["local"]))
}

#[tokio::test]
async fn a_stalled_sensor_keeps_platform_identity_and_discards_the_late_reading() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("data"), Identity::generate())?;
    let rt = Runtime::new(db, root.path().into(), None)?;
    let check_pending = || {
        let health = rt.state.lock().health.clone();
        assert_eq!(health.arch, std::env::consts::ARCH);
        assert_eq!(health.os, std::env::consts::OS);
        for local in [false, true] {
            assert_eq!(
                enabled().blocked(&health, now(), local),
                Some("Waiting for a fresh system reading")
            );
        }
    };
    check_pending();
    rt.pressure(volunteers::reading(900));
    let (release, replies) = std::sync::mpsc::channel();
    let (requested, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let probe = tokio::spawn(rt.clone().monitor_with(move |stage| {
        move || {
            *stage.lock() = "delayed test sensor";
            let _ = requested.send(());
            replies
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| Health::pending())
        }
    }));
    let limit = Duration::from_secs(4);
    tokio::time::timeout(limit, requests.recv())
        .await?
        .context("initial sensor request")?;
    tokio::time::timeout(limit, async {
        while rt.state.lock().health.total_mib > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    check_pending();
    assert!(requests.try_recv().is_err());
    release.send(volunteers::reading(900))?;
    tokio::time::timeout(limit, requests.recv())
        .await?
        .context("follow-up sensor request")?;
    check_pending();
    release.send(volunteers::reading(0))?;
    tokio::time::timeout(limit, async {
        while rt.state.lock().health.idle_secs != Some(0) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    rt.stop.cancel();
    tokio::time::timeout(limit, probe).await??;
    Ok(())
}

#[tokio::test]
async fn enrollment_waits_for_physical_memory_without_authorizing_work() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("data"), Identity::generate())?;
    let rt = Runtime::new(db, root.path().into(), None)?;
    let revision = CancellationToken::new();
    let (mib, ()) = tokio::join!(rt.installed_memory(&revision), async {
        tokio::time::sleep(Duration::from_millis(15)).await;
        let mut state = rt.state.lock();
        assert!(!state.settings.contribution.enabled && state.jobs.is_empty());
        state.health.total_mib = 8192;
    });
    assert_eq!(mib?, 8192);
    assert!(!rt.settings().contribution.enabled);
    rt.state.lock().health = Health::default();
    let (result, ()) = tokio::join!(rt.installed_memory(&revision), async {
        tokio::task::yield_now().await;
        revision.cancel();
    });
    assert_eq!(result.unwrap_err().to_string(), "setup cancelled");
    Ok(())
}

#[tokio::test]
async fn withdrawal_is_local_durable_and_independent_of_stale_grants() -> Result<()> {
    let root = tempfile::tempdir()?;
    let who = Identity::generate();
    let db = Store::open(root.path().join("data"), who.clone())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let p = db.create(project())?;
    let q = db.create(project())?;
    let mut b = local(&p, &["draft", "review"]);
    b.projects.insert(q.clone());
    let mut a = Assignment::new(project());
    a.grants.insert(b.id.clone(), ["draft".into()].into());
    let mut a2 = Assignment::new(project());
    a2.grants.insert(b.id.clone(), ["review".into()].into());
    let config = Settings {
        contribution: enabled(),
        projects: Map::from([(p.clone(), a.clone()), (q.clone(), a2.clone())]),
        bindings: Map::from([(b.id.clone(), b.clone())]),
        ..Default::default()
    };
    rt.configure(config)?;
    let profile = Profile {
        personality: None,
        name: "Fixture Worker".into(),
        presentation: "neutral".into(),
        avatar: Avatar::default(),
    };
    let agent = prompts::agent(&a.scoped(&b), &who.id(), profile.clone())?;
    let id = agent.id();
    db.append(&p, Action::Profile { agent })?;
    db.append(
        &q,
        Action::Profile {
            agent: prompts::agent(&a2.scoped(&b), &who.id(), profile.clone())?,
        },
    )?;
    let provider = rt.state.lock().adapters[&b.id].clone();
    let new_job = |project: &str| Job {
        key: format!("{project}/connect"),
        project: project.into(),
        agent: Some(id.clone()),
        task: None,
        spec: digest(&a.spec),
        epoch: db.view(project).unwrap().epoch,
        start: now(),
        op: Operation::Connect,
        provider: Some(provider.clone()),
        token: CancellationToken::new(),
    };
    let first = new_job(&p);
    let second = new_job(&q);
    let mut forbidden = new_job(&p);
    forbidden.op = Operation::Review {
        candidate: "none".into(),
    };
    assert!(
        rt.permitted(&forbidden, &db.view(&p)?)
            .unwrap_err()
            .to_string()
            .contains("project access")
    );
    for job in [&first, &second] {
        rt.state.lock().jobs.insert(job.key.clone(), job.clone());
    }
    rt.detach(&p, Some(&b.id))?;
    assert!(first.token.is_cancelled() && !second.token.is_cancelled());
    assert!(db.view(&p)?.agents[&id].capabilities.is_empty());
    assert_eq!(db.view(&p)?.agents[&id].profile, profile);
    assert!(db.view(&q)?.agents[&id].capabilities.contains("review"));
    assert!(!rt.settings().bindings[&b.id].projects.contains(&p));
    assert!(rt.settings().projects[&p].grants.is_empty());
    assert!(rt.permitted(&new_job(&p), &db.view(&p)?).is_err());
    let mut changed = project();
    changed.vision = "Changed scope".into();
    let previous = Some(digest(&db.view(&p)?.spec));
    db.append(
        &p,
        Action::Project {
            spec: Box::new(changed.clone()),
            previous: previous.clone(),
        },
    )?;
    assert!(
        db.append(
            &p,
            Action::Project {
                spec: Box::new(changed),
                previous
            }
        )
        .unwrap_err()
        .to_string()
        .contains("project changed")
    );
    assert!(rt.settings().validate(&db).is_err());
    rt.detach(&p, None)?;
    assert!(!second.token.is_cancelled());
    let again = Runtime::new(db.clone(), root.path().into(), None)?;
    assert!(!again.settings().projects.contains_key(&p));
    assert_eq!(
        again.state.lock().adapters[&b.id].binding().projects,
        [q.clone()].into()
    );
    rt.detach(&q, None)?;
    assert!(second.token.is_cancelled());
    assert!(rt.settings().bindings.is_empty());
    assert!(rt.state.lock().adapters.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires a signed isolated VM helper and development tools"]
async fn baseline_compares_the_pinned_checkout_without_agents() -> Result<()> {
    let root = tempfile::tempdir()?;
    let h = root.path();
    let scratch = h.join("guest");
    let checkout = h.join("fixture");
    std::fs::create_dir_all(&checkout)?;
    std::fs::create_dir_all(&scratch)?;
    git(&checkout, &["init", "-qb", "main"])?;
    std::fs::write(checkout.join("value"), "pinned")?;
    git(&checkout, &["add", "value"])?;
    git(&checkout, &["commit", "-qm", "first"])?;
    let revision = git(&checkout, &["rev-parse", "HEAD"])?;
    std::fs::write(checkout.join("value"), "unsaved")?;
    let mut spec = ProjectSpec::observe("Preflight", "Run the pinned fixture in the guest");
    spec.repos.push(Repository {
        name: "fixture".into(),
        branch: "main".into(),
        revision: revision.clone(),
        remote: "local/fixture".into(),
        inputs: vec!["value".into()],
        writable: vec![],
        generated: vec![],
        excluded: vec![],
    });
    spec.toolchains.insert("python3".into(), "3.12.16".into());
    for (name, cmd) in [
        (
            "positive",
            "python3 -c 'print(\"visible\")'; test \"$(cat value)\" = pinned; echo local-only >value",
        ),
        ("negative", "echo 'baseline known failure' >&2;exit 19"),
    ] {
        spec.checks.push(Check {
            name: name.into(),
            repo: "fixture".into(),
            argv: vec!["sh".into(), "-ec".into(), cmd.into()],
            visual: false,
            capture_after_stdout: None,
            expected_stdout: None,
        });
    }
    let db = Store::open(h.join("data"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), h.into(), None)?;
    let p = db.create(spec.clone())?;
    let mut a = Assignment::new(spec.clone());
    a.roots.insert("fixture".into(), checkout.clone());
    let mut vm = environment(&scratch)?;
    let helper = h.join("kithrail-vm");
    let unavailable = h.join("helper-offline");
    std::fs::copy(&vm.helper, &helper)?;
    vm.helper = helper.clone();
    rt.configure(Settings {
        vm: Some(vm),
        contribution: enabled(),
        projects: Map::from([(p.clone(), a)]),
        ..Default::default()
    })?;
    rt.state.lock().health = Health {
        total_mib: 16384,
        free_mib: 8192,
        on_ac: Some(true),
        ..Default::default()
    };
    let before = db.record_ids(&p)?;
    // Simulate a missing VM helper between passes without modifying the installation.
    std::fs::rename(&helper, &unavailable)?;
    let unavailable_report = rt.dashboard(Some(&p))?;
    assert!(
        unavailable_report["guest_issue"]
            .as_str()
            .is_some_and(|s| s.contains("helper"))
    );
    assert_eq!(unavailable_report["vm"]["compatible"], false);
    assert!(
        rt.control(Control::Baseline { project: p.clone() })
            .await
            .is_err()
    );
    assert!(rt.state.lock().jobs.is_empty());
    assert!(scratch.read_dir()?.next().is_none());
    std::fs::rename(&unavailable, &helper)?;
    let restored = rt.dashboard(Some(&p))?;
    assert!(restored["guest_issue"].is_null());
    assert_eq!(restored["vm"]["compatible"], true);
    rt.control(Control::Baseline { project: p.clone() }).await?;
    assert!(
        rt.control(Control::Baseline { project: p.clone() })
            .await
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(100), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    let d = rt.dashboard(Some(&p))?;
    let report = &d["baseline"];
    println!("{report}");
    assert_eq!(report["passed"], false);
    assert_eq!(report["checks"][0]["passed"], true);
    assert_eq!(report["checks"][0]["output"], "visible");
    assert_eq!(
        report["sources"],
        json!({"layered":false,"files":1,"requested":1,"bytes":6,"transferred":6})
    );
    assert_eq!(report["checks"][1]["status"], 19);
    assert_eq!(report["checks"][1]["output"], "baseline known failure");
    assert!(report["phase"].is_null());
    assert_eq!(report["transfer"]["used"], 6);
    assert!(report["transfer"]["limit"].as_u64().unwrap() > 6);
    assert_eq!(report["checks"][1]["transfer_bytes"], 0);
    assert_eq!(db.record_ids(&p)?, before);
    assert_eq!(std::fs::read_to_string(checkout.join("value"))?, "unsaved");
    assert!(scratch.read_dir()?.next().is_none());
    rt.stop_local()?;
    assert!(
        rt.control(Control::Baseline { project: p.clone() })
            .await
            .is_err()
    );
    spec.vision = "New vision".into();
    db.append(
        &p,
        Action::Project {
            spec: Box::new(spec),
            previous: Some(digest(&db.view(&p)?.spec)),
        },
    )?;
    assert!(rt.dashboard(Some(&p))?["baseline"].is_null());
    Ok(())
}

// Exercise the actual per-invocation receipt with no provider I/O. A disabled
// binding also prevents launch if the cancellation select order ever changes.
pub(crate) async fn unsent_preflight(
    binding: &Binding,
    prompt: &Prompt,
    stream: Stream,
) -> Result<Completion> {
    let mut disabled = binding.clone();
    disabled.disabled = true;
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    kithrail_providers::Adapter::new(disabled)?
        .generate(prompt, &cancelled, stream)
        .await
}

struct InterruptedRoute {
    binding: Binding,
    sent: bool,
    wait_for_guest: Option<Arc<std::sync::atomic::AtomicBool>>,
}
#[async_trait]
impl Provider for InterruptedRoute {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        s: Stream,
    ) -> Result<Completion> {
        if self.sent {
            s(Update::Dispatched);
        }
        if let Some(stopped) = &self.wait_for_guest {
            token.cancelled().await;
            stopped.store(true, Ordering::Release);
            if self.sent {
                s(Update::Usage {
                    input: 18,
                    output: 5,
                });
            }
        }
        if !self.sent {
            return unsent_preflight(&self.binding, prompt, s).await;
        }
        bail!("simulated connection failure")
    }
}

#[tokio::test]
async fn only_failure_before_provider_dispatch_releases_the_hold() -> Result<()> {
    interrupted_billing(false, 1).await
}

#[tokio::test]
async fn interrupted_group_holds_prior_charges_and_only_refunds_unsent_calls() -> Result<()> {
    interrupted_billing(false, 4).await
}

#[tokio::test]
#[ignore = "uses two short-lived private guests and a simulated provider"]
async fn guest_expiry_stops_the_call_and_preserves_dispatched_holds() -> Result<()> {
    interrupted_billing(true, 1).await
}

async fn interrupted_billing(expire_guest: bool, calls_per_statement: u16) -> Result<()> {
    use kithrail_store::Allowance;
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), dir.path().into(), None)?;
    let mut spec = project();
    spec.allowed_providers.insert("claude".into());
    let p = db.create(spec.clone())?;
    let mut b = local(&p, &["assist"]);
    b.endpoint = Endpoint::Claude;
    b.family = "Claude".into();
    b.model = "fixture".into();
    b.id = "remote".into();
    b.payment = Payment::HardCap {
        account: "test".into(),
        non_reloading: true,
        calls_per_statement,
        ceiling_micros: 900,
        expires: now() + 3600,
    };
    let allowance = Allowance {
        capacity: 30,
        cap_micros: 1000,
        ..Default::default()
    };
    if calls_per_statement == 1 {
        db.configure_allowance("test", allowance)?;
    } else {
        rt.authorize(
            Source {
                provider: "claude".into(),
                account: "test".into(),
            },
            b.payment.clone(),
            allowance,
            true,
        )?;
    }
    rt.configure(Settings {
        bindings: Map::from([(b.id.clone(), b.clone())]),
        projects: Map::from([(p.clone(), Assignment::new(spec.clone()))]),
        contribution: enabled(),
        ..Default::default()
    })?;
    rt.state.lock().health = Health {
        free_mib: 8200,
        total_mib: 16384,
        on_ac: Some(true),
        ..Default::default()
    };
    for sent in [false, true] {
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let job = Job {
            key: "test-job".into(),
            project: p.clone(),
            agent: Some(workflow::identity(&db.identity().id(), &b)),
            task: None,
            spec: digest(&spec),
            epoch: db.view(&p)?.epoch,
            start: now(),
            op: Operation::Connect,
            provider: Some(Arc::new(InterruptedRoute {
                binding: b.clone(),
                sent,
                wait_for_guest: expire_guest.then(|| stopped.clone()),
            })),
            token: CancellationToken::new(),
        };
        let prompt = prompts::onboard(&b, &db.identity().id());
        // Start the group with a successful response. Both subsequent
        // failures must preserve the full original monetary hold.
        if !sent && calls_per_statement > 1 {
            let success = Job {
                provider: Some(Arc::new(Scripted {
                    binding: b.clone(),
                    name: id(),
                })),
                token: CancellationToken::new(),
                ..job.clone()
            };
            rt.generate(&success, &prompt, false).await?;
        }
        if expire_guest {
            let scratch = tempfile::tempdir()?;
            let mut cfg = environment(scratch.path())?;
            cfg.limits.seconds = 12;
            let mut guest = kithrail_isolation::Session::boot(&cfg, job.token.clone()).await?;
            let result = tokio::time::timeout(
                Duration::from_secs(19),
                rt.generate_in(&mut guest, &job, &prompt, false),
            )
            .await?;
            assert!(result.unwrap_err().to_string().contains("private guest"));
            assert!(stopped.load(Ordering::Acquire));
            assert!(
                !job.token.is_cancelled(),
                "workspace loss must count as a bounded attempt"
            );
            assert!(!rt.state.lock().retry.contains_key("provider/remote"));
            // A later turn must fail before contacting the provider or
            // reserving any more of the shared account.
            stopped.store(false, Ordering::Release);
            assert!(
                rt.generate_in(&mut guest, &job, &prompt, false)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("private guest")
            );
            assert!(!stopped.load(Ordering::Acquire));
        } else {
            assert!(rt.generate(&job, &prompt, false).await.is_err());
        }
        let ledger = db.allowance("test")?;
        assert_eq!(
            ledger.outstanding.len(),
            usize::from(sent || calls_per_statement > 1)
        );
        if calls_per_statement > 1 {
            assert_eq!(ledger.batch.as_ref().unwrap().completed, 1);
            let hold = ledger.outstanding.values().next().unwrap();
            assert_eq!((hold.units, hold.micros), (1 + u64::from(sent), 900));
            assert_eq!(exposure(&db, &b, true).is_ok(), !sent);
        } else {
            assert!(ledger.batch.is_none());
        }
        assert_eq!((ledger.spent, ledger.billed_micros), (0, 0));
        if sent {
            assert_eq!(ledger.outstanding.values().next().unwrap().micros, 900);
            assert!(exposure(&db, &b, true).is_err());
            // A different generation can reach admission after the shared
            // allowance was used up. No new request or failure is due.
            let next = Job {
                token: CancellationToken::new(),
                ..job.clone()
            };
            assert!(
                rt.generate(&next, &prompts::onboard(&b, &db.identity().id()), true)
                    .await
                    .is_err()
            );
            assert!(next.token.is_cancelled());
            assert_eq!(db.allowance("test")?.outstanding.len(), 1);
        } else if !expire_guest {
            assert!(job.token.is_cancelled());
            assert!(rt.state.lock().retry.contains_key("provider/remote"));
        }
    }
    Ok(())
}

struct Handoff {
    binding: Binding,
}
#[async_trait]
impl Provider for Handoff {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn generate(
        &self,
        p: &Prompt,
        token: &CancellationToken,
        _: Stream,
    ) -> Result<Completion> {
        let v: Value = serde_json::from_str(&p.prompt)?;
        ensure!(
            !p.prompt.contains("host-only"),
            "non-repository content escaped"
        );
        let mut response = json!({"action":"read","path":"demo/src/line.sh","arguments":"","summary":"","edits":[],"tool":""});
        if self.binding.id == "local" {
            if v.get("retrieved").is_none() {
                response["action"] = json!("search");
                response["arguments"] = json!(r#"{"query":"echo previous"}"#);
            } else if v["retrieved"].get("matches").is_some() {
                ensure!(
                    v["retrieved"]["matches"][0]["line"] == 50001,
                    "expected a deep source match"
                );
                response["action"] = json!("replace");
                response["arguments"] =
                    json!(r#"{"find":"echo previous","replace":"echo downtown"}"#);
            } else {
                ensure!(
                    v["staged"][0]["path"] == "demo/src/line.sh",
                    "draft was not staged"
                );
                token.cancel();
                bail!("simulated user activity")
            }
        } else {
            ensure!(v.get("resumed").is_some(), "draft was lost at handoff");
            if v.get("retrieved").is_none() {
                response["arguments"] = json!(r#"{"line":50001}"#);
            } else if v["staged"].as_array().unwrap().len() == 1 {
                ensure!(
                    v["retrieved"]["text"] == "echo downtown\n",
                    "read ignored the draft"
                );
                response["action"] = json!("stage");
                response["edits"] = json!([{"repo":"demo","path":"src/location.txt","content":"downtown\n","remove":false}]);
            } else if v.get("draft_checks").is_none() {
                response["action"] = json!("check");
            } else {
                ensure!(v["draft_checks"][0]["status"] == 0, "draft checks failed");
                response["action"] = json!("submit");
                response["summary"] = json!("Switch the route and printed timetable to downtown.");
            }
        }
        Ok(Completion {
            text: response.to_string(),
            input: 30,
            output: 100,
            millis: 20,
            peak_mib: 0,
        })
    }
}

#[tokio::test]
#[ignore = "boots real VMs to test interrupted large file edits and author handoff"]
async fn resume_large_edit_across_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let repo = dir.join("checkout");
    std::fs::create_dir_all(repo.join("src"))?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    std::fs::write(
        repo.join("src/line.sh"),
        format!("{}echo previous\n", "# railway\n".repeat(50_000)),
    )?;
    git(&repo, &["add", "src"])?;
    git(&repo, &["commit", "-qm", "fixture"])?;
    let rev = git(&repo, &["rev-parse", "HEAD"])?;
    std::fs::write(repo.join("src/line.sh"), "host-only")?;
    let mut spec = ProjectSpec::observe("Handoff", "Railway route");
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "fixture/demo".into(),
        branch: "main".into(),
        revision: rev,
        inputs: vec!["src".into()],
        excluded: vec![],
        writable: vec!["src".into()],
        generated: vec![],
    });
    spec.checks.push(Check {
        name: "route".into(),
        repo: "demo".into(),
        argv: vec![
            "/bin/sh".into(),
            "-ec".into(),
            r#"test "$(sh src/line.sh)" = "$(cat src/location.txt)" && test ! -f ran && touch ran"#
                .into(),
        ],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    });
    let who = Identity::generate();
    let db = Store::open(dir.join("db"), who.clone())?;
    let rt = Runtime::new(db.clone(), dir.into(), None)?;
    let p = db.create(spec.clone())?;
    let first = local(&p, &["implement", "review"]);
    let mut second = first.clone();
    second.model = "qwen3-1.7b-q8".into();
    second.id = "second".into();
    if let Endpoint::Local { worker } = &mut second.endpoint {
        worker.model = second.model.clone();
    }
    let mut assignment = Assignment::new(spec.clone()).with_validation();
    assignment.roots.insert("demo".into(), repo.clone());
    rt.configure(Settings {
        contribution: enabled(),
        vm: Some(environment(dir)?),
        projects: Map::from([(p.clone(), assignment)]),
        bindings: Map::from([
            (first.id.clone(), first.clone()),
            (second.id.clone(), second.clone()),
        ]),
        ..Default::default()
    })?;
    let text = "Change the destination to downtown.";
    rt.event(
        &p,
        Action::Objective {
            id: "obj".into(),
            title: text.into(),
            revision: 1,
            priority: Priority::Directed,
        },
    )?;
    rt.event(
        &p,
        Action::Plan {
            objective: "obj".into(),
            revision: 1,
            tasks: prompts::rule_plan(text, &prompts::rules(text), &spec)?,
        },
    )?;
    let mut authors = std::collections::BTreeSet::new();
    for b in [&first, &second] {
        let agent = prompts::agent(
            b,
            &who.id(),
            Profile {
                personality: None,
                name: "Fixture Worker".into(),
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
        )?;
        authors.insert(agent.id());
        rt.event(&p, Action::Profile { agent })?;
    }
    let view = db.view(&p)?;
    let task = view.tasks.keys().next().unwrap().clone();
    let job = |b: &Binding, id: &str| Job {
        key: id.into(),
        project: p.clone(),
        agent: Some(workflow::identity(&who.id(), b)),
        task: Some(task.clone()),
        spec: digest(&spec),
        epoch: view.epoch,
        start: now(),
        op: Operation::Implement {
            attempt: id.into(),
            score: 94000,
        },
        provider: Some(Arc::new(Handoff { binding: b.clone() })),
        token: CancellationToken::new(),
    };
    let health = Health {
        cores: 4,
        free_mib: 8200,
        total_mib: 16384,
        on_ac: Some(true),
        ..Default::default()
    };
    rt.state.lock().health = health.clone();
    let j = job(&first, "first");
    let error = rt.perform(&j).await.unwrap_err();
    ensure!(j.token.is_cancelled(), "unexpected interruption {error}");
    ensure!(
        db.view(&p)?.attempts["first"].artifact.is_some(),
        "draft was not durable"
    );
    drop(rt);
    drop(db);
    let db = Store::open(dir.join("db"), who.clone())?;
    let rt = Runtime::new(db.clone(), dir.into(), None)?;
    rt.state.lock().health = health;
    ensure!(
        db.view(&p)?.attempts["first"].suspended,
        "restart did not release the previous claim"
    );
    // The board must not suggest a worker that dispatch will skip. A
    // task-level hold also applies to the other worker after a restart.
    let check_board = || rt.dashboard(Some(&p));
    let ready = check_board()?;
    assert_eq!(
        ready["bids"].as_array().unwrap().len(),
        2,
        "{}",
        ready["waiting"]
    );
    let normal = rt.settings().vm.unwrap().limits.seconds;
    rt.state.lock().settings.vm.as_mut().unwrap().limits.seconds = 60;
    let short = check_board()?;
    assert_eq!(short["bids"], json!([]));
    assert!(
        short["waiting"][&task]
            .to_string()
            .contains("exceeds the 60 s guest limit")
    );
    rt.state.lock().settings.vm.as_mut().unwrap().limits.seconds = normal;
    let other = db.create(ProjectSpec::observe(
        "Other",
        "Maintain a different project.",
    ))?;
    rt.state.lock().focus.policy.projects =
        kithrail_scheduler::focus::Mode::Full { project: other };
    let excluded = check_board()?;
    assert_eq!(excluded["bids"], json!([]));
    assert_eq!(
        excluded["waiting"][&task],
        json!(["Outside project focus on this computer"])
    );
    rt.state.lock().focus.policy.projects = kithrail_scheduler::focus::Mode::Dynamic;
    // Another call may still hold its place while this draft is ready to
    // resume. Never advertise a bid dispatch cannot admit.
    let busy = job(&first, "other-call");
    let rules = rt.state.lock().settings.contribution.clone();
    rt.state.lock().jobs.insert(busy.key.clone(), busy.clone());
    let full = check_board()?;
    assert_eq!(full["bids"], json!([]));
    assert!(
        full["waiting"][&task]
            .to_string()
            .contains("All work slots")
    );
    rt.state.lock().settings.contribution.slots = 2;
    let capped = check_board()?;
    assert_eq!(capped["bids"], json!([]));
    assert!(
        capped["waiting"][&task]
            .to_string()
            .contains("Provider at its agent limit")
    );
    rt.state.lock().settings.contribution.provider_slots.local = 2;
    let free = check_board()?;
    assert_eq!(free["bids"].as_array().unwrap().len(), 1);
    assert_eq!(
        free["bids"][0]["agent"],
        workflow::identity(&who.id(), &second)
    );
    assert!(free["waiting"][&task].is_null());
    {
        let mut state = rt.state.lock();
        let need = workflow::job_load(
            Some(&first),
            state.settings.vm.as_ref().map(|vm| &vm.limits),
            workflow::Residency::Concurrent,
        );
        let partial = reservations::Load {
            memory_mib: need.memory_mib + 997,
            disk_mib: 5000,
        };
        assert!(state.reservations.acquire(&busy.key, partial, need));
    }
    let held = check_board()?;
    assert_eq!(held["bids"], json!([]));
    let why = held["waiting"][&task].to_string();
    assert!(
        why.contains("4608 MiB of memory, 997 MiB available"),
        "{why}"
    );
    {
        let mut state = rt.state.lock();
        state.reservations.release(&busy.key);
        state.jobs.remove(&busy.key);
        state.settings.contribution = rules;
    }
    assert_eq!(check_board()?["bids"].as_array().unwrap().len(), 2);
    let retry = now() + 180;
    let first_key = format!("provider/{}", first.id);
    let second_key = format!("provider/{}", second.id);
    let work_key = format!("{p}/work/{task}");
    // The second worker is the only independent reviewer if the original
    // author resumes. A binding delay removes both its bid and its vote.
    let original = workflow::identity(&who.id(), &first);
    let reviewers = |board: &Value| {
        let bid = board["bids"]
            .as_array()
            .unwrap()
            .iter()
            .find(|bid| bid["agent"] == original)
            .unwrap();
        bid["review_path"]["eligible"].as_u64().unwrap()
    };
    assert_eq!(reviewers(&ready), 1);
    rt.state.lock().retry.insert(second_key.clone(), retry);
    let reduced = check_board()?;
    assert_eq!(reduced["bids"].as_array().unwrap().len(), 1);
    assert_eq!(reviewers(&reduced), 0);
    rt.state.lock().retry.insert(second_key.clone(), now());
    assert_eq!(reviewers(&check_board()?), 1);
    rt.state.lock().retry.insert(first_key, retry);
    let available = check_board()?;
    assert_eq!(available["bids"].as_array().unwrap().len(), 1);
    assert_eq!(
        available["bids"][0]["agent"],
        workflow::identity(&who.id(), &second)
    );
    assert!(available["waiting"][&task].is_null());
    rt.state.lock().retry.insert(second_key.clone(), retry + 60);
    let paused = check_board()?;
    assert_eq!(paused["bids"], json!([]));
    assert_eq!(paused["work_retries"][&task], retry);
    assert!(
        paused["waiting"][&task][0]
            .as_str()
            .unwrap()
            .contains("Retry in")
    );
    rt.state.lock().retry.insert(work_key.clone(), retry + 120);
    rt.state.lock().retry.insert(second_key, now());
    let both = check_board()?;
    assert_eq!(both["bids"], json!([]));
    assert_eq!(both["work_retries"][&task], retry + 120);
    rt.state.lock().retry.insert(work_key, now());
    assert_eq!(check_board()?["bids"].as_array().unwrap().len(), 1);
    rt.perform(&job(&second, "next")).await?;
    let view = db.view(&p)?;
    let c = view.candidates.values().next().context("no candidate")?;
    assert_eq!(c.authors, authors);
    let measurements = db.generation_stats(&p)?;
    assert_eq!(measurements.len(), 2);
    assert_eq!(measurements.iter().map(|m| m.interruptions).sum::<u64>(), 1);
    assert!(
        measurements
            .iter()
            .all(|m| m.activity == "Implementing" && m.input > 0 && m.output > 0)
    );
    let exported = dir.join("change.patch");
    let save = || Control::SavePatch {
        project: p.clone(),
        candidate: c.id.clone(),
        repo: "demo".into(),
        output: exported.clone(),
    };
    let saved = rt.control(save()).await?;
    assert!(saved["bytes"].as_u64().unwrap_or_default() > 100);
    assert!(rt.control(save()).await.is_err());
    assert!(std::fs::read_to_string(&exported)?.contains("+echo downtown"));
    let cs = rt.load_change(&view, c)?;
    let tree = rt.tree(&view).await?;
    let patch = cs.review_parts(&tree, 2048, 3).await?.join("");
    assert!(
        patch.contains("-echo previous")
            && patch.contains("+echo downtown")
            && patch.contains("location.txt")
    );
    let validator = Job {
        provider: None,
        agent: None,
        op: Operation::Validate {
            candidate: c.id.clone(),
        },
        ..job(&first, "validate")
    };
    rt.perform(&validator).await?;
    let updated = db.view(&p)?;
    rt.verify(&updated, &updated.candidates[&c.id])?;
    assert_eq!(
        std::fs::read_to_string(repo.join("src/line.sh"))?,
        "host-only"
    );
    assert!(!repo.join("src/location.txt").exists() && !repo.join("ran").exists());
    Ok(())
}

struct MemoryBound(Binding);
#[async_trait]
impl Provider for MemoryBound {
    fn binding(&self) -> &Binding {
        &self.0
    }
    async fn generate(&self, _: &Prompt, _: &CancellationToken, _: Stream) -> Result<Completion> {
        Err(kithrail_inference::ModelMemory.into())
    }
}
#[tokio::test]
async fn loaded_node_defers_only_the_busy_model() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let p = db.create(project())?;
    let b = local(&p, &["draft"]);
    rt.configure(Settings {
        bindings: Map::from([(b.id.clone(), b.clone())]),
        projects: Map::from([(p.clone(), Assignment::new(project()))]),
        contribution: enabled(),
        ..Default::default()
    })?;
    rt.state.lock().health = Health {
        free_mib: 8000,
        total_mib: 16384,
        ..Default::default()
    };
    let v = db.view(&p)?;
    let job = Job {
        key: format!("{p}/connect/local"),
        agent: Some(workflow::identity(&db.identity().id(), &b)),
        project: p.clone(),
        task: None,
        spec: digest(&v.spec),
        epoch: v.epoch,
        start: now(),
        op: Operation::Connect,
        provider: Some(Arc::new(MemoryBound(b.clone()))),
        token: CancellationToken::new(),
    };
    assert!(
        rt.generate(&job, &prompts::onboard(&b, &db.identity().id()), false)
            .await
            .unwrap_err()
            .is::<kithrail_inference::ModelMemory>()
    );
    assert!(job.token.is_cancelled());
    assert!(rt.state.lock().retry["provider/local"] > now());
    let usage = db.generation_stats(&p)?;
    assert_eq!((usage[0].failures, usage[0].interruptions), (0, 1));
    rt.control(Control::Refresh { project: p }).await?;
    assert!(rt.state.lock().retry.is_empty());
    Ok(())
}

fn discovery_agent(db: &Store, p: &str) -> Result<Id> {
    let agent = prompts::agent(
        &local(p, &["discover", "assist"]),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    db.append(
        p,
        Action::Profile {
            agent: agent.clone(),
        },
    )?;
    Ok(agent.id())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a real disposable VM"]
async fn renewed_maintenance_waits_for_activity_consent_and_a_prior_delivery() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("test.db"), Identity::generate())?;
    // A renewal needs a source that has not already been adopted.
    let mut spec = project();
    spec.vision = format!(
        "Missing service numbers leave blank headings.\n{}",
        spec.vision
    );
    let p = db.create(spec)?;
    let original = crate::renewals::seed_idle_grant(&db, &p)?;
    let expected = db.view(&p)?.maintenance_basis(now()).unwrap();
    let agent = discovery_agent(&db, &p)?;
    let vm = root.path().join("scratch");
    std::fs::create_dir(&vm)?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let skills = ["discover", "assist"];
    start(&rt, &p, environment(&vm)?, &skills)?;
    let install = || {
        rt.state.lock().adapters.insert(
            "local".into(),
            Arc::new(Scripted {
                binding: local(&p, &skills),
                name: "Fixture Worker".into(),
            }),
        );
    };
    install();
    rt.dispatch()?;
    assert!(
        rt.state.lock().jobs.is_empty(),
        "a renewal cannot authorize local models"
    );
    let mut config = rt.settings();
    config.projects.get_mut(&p).unwrap().discover = true;
    config.contribution.idle_seconds = 600;
    rt.configure(config)?;
    install();
    for idle in [None, Some(599)] {
        rt.state.lock().health.idle_secs = idle;
        rt.dispatch()?;
        assert!(
            rt.state.lock().jobs.is_empty(),
            "wait for the owner's idle threshold"
        );
        assert!(db.local::<Id>(&workflow::discovery_key(&p))?.is_none());
    }
    rt.state.lock().health.idle_secs = Some(601);
    rt.dispatch()?;
    tokio::time::timeout(Duration::from_secs(45), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    })
    .await?;
    let v = db.view(&p)?;
    assert_eq!(
        v.maintenance.len(),
        2,
        "{:?}",
        serde_json::to_value(&rt.state.lock().feed)?
    );
    let source = &v.maintenance[&expected];
    assert_eq!(source.agent, agent);
    assert_eq!(source.renewal.as_ref().unwrap().predecessor, original);
    assert_eq!(v.renewal_progress(now()).phase, RenewalPhase::Exhausted);
    assert_eq!(
        db.local::<Id>(&workflow::discovery_key(&p))?,
        Some(expected)
    );
    assert!(vm.read_dir()?.next().is_none());
    db.rebuild(&p)?;
    assert_eq!(digest(&v), digest(&db.view(&p)?));
    Ok(())
}
#[test]
fn maintenance_proposals_converge_and_do_not_retrigger() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("one"), Identity::generate())?;
    let peer = Store::open(root.path().join("two"), Identity::generate())?;
    let p = db.create(project())?;
    let invite = db.invite(
        &p,
        Grant {
            device: peer.identity().device(),
            role: Role::Executor,
            expires: 0,
            trusted: false,
        },
        600,
    )?;
    peer.join(&db.identity().id(), &invite)?;
    peer.ingest(&p, &db.records(&p, &db.record_ids(&p)?)?)?;
    let a = discovery_agent(&db, &p)?;
    let b = discovery_agent(&peer, &p)?;
    let propose = |agent: &str, basis: &str, title: &str| Action::Opportunity {
        agent: agent.into(),
        basis: basis.into(),
        title: title.into(),
        reference: "railway across a small valley".into(),
        evidence:
            "Stop identifiers must be unique to find the correct platform. Add a timetable check."
                .into(),
    };
    let initial = db.view(&p)?.discovery_basis().unwrap();
    assert!(
        db.append(&p, propose(&a, &initial, "Publish a new release"))
            .is_err()
    );
    db.append(&p, propose(&a, &initial, "Detect duplicate stop names"))?;
    peer.append(&p, propose(&b, &initial, "Check platform numbering gaps"))?;
    let left = db.records(&p, &db.record_ids(&p)?)?;
    db.ingest(&p, &peer.records(&p, &peer.record_ids(&p)?)?)?;
    peer.ingest(&p, &left)?;
    db.rebuild(&p)?;
    let v = db.view(&p)?;
    assert_eq!(digest(&v), digest(&peer.view(&p)?));
    assert_eq!(
        (v.objectives.len(), v.knowledge.len(), v.conflicts.len()),
        (1, 1, 1)
    );
    assert_eq!(db.decisions(&v, "timetable", 4096)?.len(), 1);
    let title = &v.objectives[&initial].title;
    let origin = &v.maintenance[&initial];
    assert_eq!(
        origin.agent,
        if title == "Detect duplicate stop names" {
            a.clone()
        } else {
            b.clone()
        }
    );
    assert_eq!(v.knowledge[&origin.note].title, *title);
    assert!(v.origins.is_empty());
    let reader = Runtime::new(peer.clone(), root.path().join("peer-reader"), None)?;
    let recap = reader.recap(Some(&p), false, None, None)?;
    assert_eq!(recap["items"][0]["source"], "maintenance");
    assert_eq!(recap["items"][0]["maintenance"], json!(origin));
    assert!(!recap.to_string().contains("timetable check"));
    let summary = reader.outcome(&p, Some(&initial), None)?;
    assert_eq!(summary["maintenance"], json!(origin));
    assert!(summary["origin"].is_null());
    let close = |key: &str, text: &str| -> Result<()> {
        assert!(db.view(&p)?.discovery_basis().is_none());
        db.append(
            &p,
            Action::Plan {
                objective: key.into(),
                revision: 1,
                tasks: prompts::rule_plan(text, &prompts::rules(text), &project())?,
            },
        )?;
        assert!(db.view(&p)?.discovery_basis().is_none());
        for t in db.view(&p)?.tasks.values().filter(|t| t.objective == key) {
            db.append(
                &p,
                Action::Cancel {
                    task: t.id.clone(),
                    round: t.round,
                },
            )?;
        }
        Ok(())
    };
    close(&initial, title)?;
    assert!(db.view(&p)?.discovery_basis().is_none());
    let directed = "Document the conductor schedule";
    db.append(
        &p,
        Action::Objective {
            id: "schedule".into(),
            title: directed.into(),
            revision: 1,
            priority: Priority::Directed,
        },
    )?;
    close("schedule", directed)?;
    let next = db.view(&p)?.discovery_basis().unwrap();
    assert_ne!(initial, next);
    assert!(
        db.append(
            &p,
            propose(&a, &next, &format!("{}!", title.to_uppercase()))
        )
        .is_err()
    );
    db.append(
        &p,
        propose(&a, &next, "Check that adjacent departure times agree"),
    )?;
    assert_eq!(db.view(&p)?.objectives.len(), 3);
    let v = db.view(&p)?;
    assert_eq!(v.maintenance.len(), 2);
    assert!(!v.maintenance.contains_key("schedule"));
    db.append(
        &p,
        Action::Objective {
            id: next.clone(),
            title: "Investigate conflicting departures using the May schedule".into(),
            priority: Priority::Directed,
            revision: 2,
        },
    )?;
    db.rebuild(&p)?;
    assert_eq!(&db.view(&p)?.maintenance[&next], &v.maintenance[&next]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a real disposable VM"]
async fn idle_proposal_honors_explicit_consent_and_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("test.db"), Identity::generate())?;
    let p = db.create(project())?;
    let agent = discovery_agent(&db, &p)?;
    let vm = root.path().join("scratch");
    std::fs::create_dir(&vm)?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let skills = ["discover", "assist"];
    start(&rt, &p, environment(&vm)?, &skills)?;
    let adapter = Arc::new(Scripted {
        binding: local(&p, &skills),
        name: db.view(&p)?.agents[&agent].profile.name.clone(),
    });
    rt.state
        .lock()
        .adapters
        .insert("local".into(), adapter.clone());
    rt.dispatch()?;
    assert!(rt.state.lock().jobs.is_empty());
    let mut settings = rt.settings();
    settings.projects.get_mut(&p).unwrap().discover = true;
    rt.configure(settings)?;
    rt.state.lock().adapters.insert("local".into(), adapter);
    rt.dispatch()?;
    tokio::time::timeout(Duration::from_secs(45), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    })
    .await?;
    let v = db.view(&p)?;
    assert_eq!(
        v.objectives.len(),
        1,
        "{:?}",
        serde_json::to_value(&rt.state.lock().feed)?
    );
    let note = v.knowledge.values().next().unwrap();
    assert!(note.links.contains(&agent));
    assert!(vm.read_dir()?.next().is_none());
    let again = Runtime::new(db.clone(), root.path().into(), None)?;
    assert_eq!(
        db.local::<Id>(&workflow::discovery_key(&p))?.as_ref(),
        v.objectives.keys().next()
    );
    again.dispatch()?;
    assert!(again.state.lock().jobs.is_empty());
    unconfirmed_discovery().await
}

async fn unconfirmed_discovery() -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let path = home.path().join("discovery.db");
    let open = || Runtime::new(Store::open(&path, who.clone())?, home.path().into(), None);
    let rt = open()?;
    let (p, [first, sibling, alternative]) =
        single_turn_workers(&rt, home.path(), &["discover", "assist"])?;
    let basis = rt.db.view(&p)?.maintenance_basis(now()).unwrap();
    dispatch_with_lost_hosted_reply(&rt, &[&first]).await?;
    let held = rt.db.allowance("shared")?;
    assert_eq!(held.outstanding.len(), 1);
    assert_eq!((held.spent, held.billed_micros), (0, 0));
    assert!(rt.db.view(&p)?.objectives.is_empty());
    assert!(rt.db.local::<Id>(&workflow::discovery_key(&p))?.is_none());
    drop(rt);

    let rt = open()?;
    assert!(exposure(&rt.db, &sibling, false).is_ok());
    dispatch_with_lost_hosted_reply(&rt, &[&sibling]).await?;
    assert_eq!(rt.db.allowance("shared")?, held);
    let status = rt.maintenance_status(&rt.db.view(&p)?)?;
    let (id, _) = held.outstanding.first_key_value().unwrap();
    assert_eq!(
        status["subscription_hold"]["reservations"],
        json!({"shared":id})
    );
    dispatch_with_lost_hosted_reply(&rt, &[&first, &sibling, &alternative]).await?;
    let view = rt.db.view(&p)?;
    assert!(rt.maintenance_status(&view)?["subscription_hold"].is_null());
    assert_eq!(view.objectives.len(), 1);
    assert!(view.objectives.contains_key(&basis));
    let author = workflow::identity(&who.id(), &alternative);
    assert!(
        view.knowledge
            .values()
            .any(|note| note.links.contains(&author))
    );
    assert_eq!(
        rt.db.local::<Id>(&workflow::discovery_key(&p))?,
        Some(basis)
    );
    assert_eq!(rt.db.account_usage("shared")?.tokens.calls, 1);
    assert_eq!(rt.db.allowance("shared")?, held);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "needs a private guest for the assisting worker"]
async fn assistance_resumes_peer_and_preserves_independence() -> Result<()> {
    let root = tempfile::tempdir()?;
    let scratch = root.path().join("scratch");
    std::fs::create_dir(&scratch)?;
    let db = Store::open(root.path().join("requester"), Identity::generate())?;
    let peer = Store::open(root.path().join("helper"), Identity::generate())?;
    let p = db.create(project())?;
    let invite = db.invite(
        &p,
        Grant {
            device: peer.identity().device(),
            role: Role::Executor,
            expires: 0,
            trusted: true,
        },
        600,
    )?;
    peer.join(&db.identity().id(), &invite)?;
    let author = prompts::agent(
        &local(&p, &["implement", "assist"]),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    db.append(
        &p,
        Action::Profile {
            agent: author.clone(),
        },
    )?;
    let text = "Check the passenger route";
    db.append(
        &p,
        Action::Objective {
            id: "station".into(),
            title: text.into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    db.append(
        &p,
        Action::Plan {
            objective: "station".into(),
            revision: 1,
            tasks: prompts::rule_plan(text, &prompts::rules(text), &project())?,
        },
    )?;
    let task = db.view(&p)?.tasks.keys().next().unwrap().clone();
    let copy = |a: &Store, b: &Store| b.ingest(&p, &a.records(&p, &a.record_ids(&p)?)?);
    copy(&db, &peer)?;
    let roles = ["assist", "review"];
    let responder = prompts::agent(
        &local(&p, &roles),
        &peer.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    peer.append(
        &p,
        Action::Profile {
            agent: responder.clone(),
        },
    )?;
    copy(&peer, &db)?;
    let rt = Runtime::new(peer.clone(), root.path().into(), None)?;
    start(&rt, &p, environment(&scratch)?, &roles)?;
    let panel = allocation::register_panel(&rt, &p)?;
    rt.state.lock().adapters.insert(
        "local".into(),
        Arc::new(Scripted {
            binding: local(&p, &roles),
            name: responder.profile.name.clone(),
        }),
    );
    let answer = async || -> Result<()> {
        copy(&db, &peer)?;
        assert_eq!(peer.view(&p)?.unanswered().len(), 1);
        rt.dispatch()?;
        tokio::time::timeout(Duration::from_secs(45), async {
            while !rt.state.lock().jobs.is_empty() {
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        })
        .await?;
        assert!(
            peer.view(&p)?.unanswered().is_empty(),
            "{:?}",
            serde_json::to_value(&rt.state.lock().feed)?
        );
        copy(&peer, &db)?;
        Ok(())
    };
    let request = db
        .append(
            &p,
            Action::Mention {
                task: task.clone(),
                round: 0,
                target: responder.id(),
                text: "How can we verify the station?".into(),
            },
        )?
        .hash();
    assert!(
        db.append(
            &p,
            Action::Advice {
                request,
                agent: Some(author.id()),
                text: "This reply is from the wrong agent.".into()
            }
        )
        .is_err()
    );
    answer().await?;
    let begin = |id: &str| -> Result<()> {
        db.append(
            &p,
            Action::Claim {
                basis: None,
                task: task.clone(),
                attempt: id.into(),
                agent: author.id(),
                score: 12000,
                until: now() + 600,
            },
        )?;
        db.append(&p, Action::Start { attempt: id.into() })?;
        Ok(())
    };
    begin("active")?;
    let artifact = db.put(&p, b"partial edit")?;
    let request = db
        .append(
            &p,
            Action::Handoff {
                attempt: "active".into(),
                summary: "Which timetable should I check?".into(),
                artifact: Some(artifact.clone()),
                usage: Usage {
                    input: 42,
                    ..Default::default()
                },
            },
        )?
        .hash();
    assert!(
        db.append(
            &p,
            Action::Advice {
                request: request.clone(),
                agent: Some(author.id()),
                text: "I might be able to answer myself.".into()
            }
        )
        .is_err()
    );
    let cap = kithrail_scheduler::Capacity {
        authorized: true,
        available: true,
        isolated: true,
        funding: Some(kithrail_scheduler::Funding::LOCAL),
        architecture: "aarch64".into(),
        tools: Default::default(),
        cores: 2,
        ram_mib: 2048,
        disk_mib: 2048,
        gpu: false,
        token_limit: 4096,
        seconds: 500,
    };
    let available = |at| -> Result<usize> {
        Ok(kithrail_scheduler::queue(&db.view(&p)?, &[(author.clone(), cap.clone())], at, 1).len())
    };
    assert_eq!(available(now())?, 0);
    assert_eq!(available(now() + 121)?, 1);
    answer().await?;
    assert_eq!(available(now())?, 1);
    let last = db.view(&p)?.messages.pop().unwrap();
    assert_eq!(last.reply_to, Some(request));
    assert_eq!(last.agent, Some(responder.id()));
    begin("resumed")?;
    db.append(
        &p,
        Action::Checkpoint {
            attempt: "resumed".into(),
            continued_from: Some("active".into()),
            summary: "Resuming the saved work".into(),
            artifact: Some(artifact),
            suspend: false,
        },
    )?;
    db.append(
        &p,
        Action::Submit {
            rebased_from: None,
            attempt: "resumed".into(),
            artifact: db.put(&p, b"complete answer")?,
            changes: Default::default(),
            coauthors: Default::default(),
            usage: Usage::default(),
        },
    )?;
    db.rebuild(&p)?;
    let v = db.view(&p)?;
    let c = v.candidates.values().next().unwrap();
    assert!(c.authors.contains(&responder.id()));
    assert!(!kithrail_scheduler::can_review(c, &responder));
    assert_eq!(panel.len(), 2);
    for id in panel {
        assert!(kithrail_scheduler::can_review(c, &v.agents[&id]));
    }
    assert!(scratch.read_dir()?.next().is_none());
    assert_eq!(v.attempts["active"].usage.input, 42);
    unconfirmed_assistance().await
}

// These scripts replace every adapter, including when reopening the profile.
// The local assistant can respond. All included routes lose the reply after dispatch.
async fn dispatch_with_lost_hosted_reply(rt: &Arc<Runtime>, routes: &[&Binding]) -> Result<()> {
    let mut adapters = Map::new();
    for &binding in routes {
        let adapter: Arc<dyn Provider> = if binding.payment == Payment::Free {
            Arc::new(Scripted {
                binding: binding.clone(),
                name: "Fixture Worker".into(),
            })
        } else {
            Arc::new(InterruptedRoute {
                binding: binding.clone(),
                sent: true,
                wait_for_guest: None,
            })
        };
        adapters.insert(binding.id.clone(), adapter);
    }
    dispatch_scripts(rt, adapters).await
}

async fn dispatch_scripts(rt: &Arc<Runtime>, adapters: Map<Arc<dyn Provider>>) -> Result<()> {
    rt.state.lock().adapters = adapters;
    rt.pressure(volunteers::reading(600));
    rt.dispatch()?;
    tokio::time::timeout(Duration::from_secs(45), async {
        while !rt.state.lock().jobs.is_empty() {
            // This fixture has no device monitor. Keep its chosen reading
            // current during guest startup, as the live monitor would.
            volunteers::sample_while_idle(rt, 600);
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    })
    .await?;
    Ok(())
}

fn single_turn_workers(rt: &Runtime, scratch: &Path, roles: &[&str]) -> Result<(Id, [Binding; 3])> {
    let mut spec = project();
    spec.allowed_providers.insert("codex".into());
    let p = rt.db.create(spec.clone())?;
    let mut setup = Assignment::new(spec);
    setup.discover = roles.contains(&"discover");
    let first = coverage::included(&p, "first", roles);
    let sibling = coverage::sibling(&first, "sibling");
    let alternative = local(&p, roles);
    let mut bindings = Map::new();
    for binding in [&first, &sibling, &alternative] {
        coverage::register(&rt.db, &p, &setup, binding)?;
        bindings.insert(binding.id.clone(), binding.clone());
    }
    rt.db.configure_allowance(
        "shared",
        kithrail_store::Allowance {
            capacity: 8,
            ..Default::default()
        },
    )?;
    rt.configure(Settings {
        contribution: enabled(),
        vm: Some(environment(scratch)?),
        projects: Map::from([(p.clone(), setup)]),
        bindings,
        ..Default::default()
    })?;
    Ok((p, [first, sibling, alternative]))
}

struct RejectedAdvice {
    binding: Binding,
    schema_valid: bool,
}

#[async_trait]
impl Provider for RejectedAdvice {
    fn binding(&self) -> &Binding {
        &self.binding
    }

    async fn generate(
        &self,
        p: &Prompt,
        _: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        assert!(p.schema.as_ref().unwrap()["properties"]["reply"].is_object());
        // Neither a returned completion nor a completed schema failure needs
        // a separate Dispatched event to establish that a call took place.
        if !self.schema_valid {
            stream(Update::Usage {
                input: 19,
                output: 4,
            });
            bail!(kithrail_providers::InvalidOutput);
        }
        Ok(Completion {
            text: json!({"reply":"OK"}).to_string(),
            input: 23,
            output: 3,
            millis: 20,
            peak_mib: 0,
        })
    }
}

async fn unconfirmed_assistance() -> Result<()> {
    assistance_recovery(false).await?;
    assistance_recovery(true).await
}

async fn assistance_recovery(invalid: bool) -> Result<()> {
    let home = tempfile::tempdir()?;
    let who = Identity::generate();
    let path = home.path().join("assistance.db");
    let open = || Runtime::new(Store::open(&path, who.clone())?, home.path().into(), None);
    let rt = open()?;
    let (p, [first, sibling, alternative]) = single_turn_workers(&rt, home.path(), &["assist"])?;
    let spec = rt.db.view(&p)?.spec;
    let title = "Check the passenger route";
    rt.db.append(
        &p,
        Action::Objective {
            id: "route".into(),
            title: title.into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    rt.db.append(
        &p,
        Action::Plan {
            objective: "route".into(),
            revision: 1,
            tasks: prompts::rule_plan(title, &prompts::rules(title), &spec)?,
        },
    )?;
    let task = rt.db.view(&p)?.tasks.keys().next().unwrap().clone();
    let question = rt
        .db
        .append(
            &p,
            Action::Message {
                channel: Channel::Assistance(task.clone()),
                agent: None,
                text: "Which timetable should I check?".into(),
            },
        )?
        .hash();
    if invalid {
        let adapter: Arc<dyn Provider> = Arc::new(RejectedAdvice {
            binding: first.clone(),
            schema_valid: true,
        });
        dispatch_scripts(&rt, Map::from([(first.id.clone(), adapter)])).await?;
    } else {
        dispatch_with_lost_hosted_reply(&rt, &[&first]).await?;
    }
    let held = rt.db.allowance("shared")?;
    assert_eq!(held.outstanding.len(), 1, "{:?}", rt.state.lock().feed);
    assert_eq!(held.pending_work.len(), 1);
    assert_eq!(held.spent, 0);
    assert_eq!(rt.db.view(&p)?.unanswered()[0].id, question);
    assert!(
        !rt.state
            .lock()
            .retry
            .contains_key(&format!("{p}/assist/{question}"))
    );
    if invalid {
        let usage = rt.db.account_usage("shared")?.tokens;
        assert_eq!((usage.calls, usage.input, usage.output), (1, 23, 3));
        let stats = rt.db.generation_stats(&p)?;
        assert_eq!((stats[0].calls, stats[0].failures), (1, 1));
    }
    drop(rt);

    // A different model on the same account must not repeat the lost turn.
    let rt = open()?;
    assert!(exposure(&rt.db, &sibling, false).is_ok());
    dispatch_with_lost_hosted_reply(&rt, &[&sibling]).await?;
    assert_eq!(rt.db.allowance("shared")?, held);
    // A different question is eligible, but its target must still be honored.
    let mention = rt
        .db
        .append(
            &p,
            Action::Mention {
                task,
                round: 0,
                target: workflow::identity(&who.id(), &sibling),
                text: "Which station is the terminus?".into(),
            },
        )?
        .hash();
    if invalid {
        let adapter: Arc<dyn Provider> = Arc::new(RejectedAdvice {
            binding: sibling.clone(),
            schema_valid: false,
        });
        dispatch_scripts(&rt, Map::from([(sibling.id.clone(), adapter)])).await?;
    } else {
        dispatch_with_lost_hosted_reply(&rt, &[&sibling]).await?;
    }
    let both = rt.db.allowance("shared")?;
    assert_eq!(both.outstanding.len(), 2);
    assert_eq!(both.pending_work.len(), 2);
    assert_eq!((both.spent, both.billed_micros), (0, 0));
    dispatch_with_lost_hosted_reply(&rt, &[&first, &sibling, &alternative]).await?;
    let view = rt.db.view(&p)?;
    let unanswered = view.unanswered();
    assert_eq!(unanswered.len(), 1);
    assert_eq!(unanswered[0].id, mention);
    let reply = view.messages.last().unwrap();
    assert_eq!(reply.reply_to.as_ref(), Some(&question));
    assert_eq!(
        reply.agent,
        Some(workflow::identity(&who.id(), &alternative))
    );
    drop(rt);

    let rt = open()?;
    dispatch_with_lost_hosted_reply(&rt, &[&first, &sibling, &alternative]).await?;
    assert_eq!(rt.db.view(&p)?.unanswered()[0].id, mention);
    assert_eq!(rt.db.account_usage("shared")?.tokens.calls, 2);
    assert_eq!(rt.db.allowance("shared")?, both);
    if invalid {
        let usage = rt.db.account_usage("shared")?.tokens;
        assert_eq!((usage.input, usage.output, usage.unreported), (42, 7, 0));
        // Only the owner can clear the targeted turn. A successful answer
        // must leave the earlier question's unresolved charge intact.
        let (reservation, charge) = both
            .outstanding
            .iter()
            .find(|(key, _)| !held.outstanding.contains_key(*key))
            .unwrap();
        rt.settle_account("shared", reservation, charge)?;
        let adapter: Arc<dyn Provider> = Arc::new(Scripted {
            binding: sibling.clone(),
            name: "Fixture Worker".into(),
        });
        dispatch_scripts(&rt, Map::from([(sibling.id.clone(), adapter)])).await?;
        let view = rt.db.view(&p)?;
        assert!(view.unanswered().is_empty());
        let reply = view.messages.last().unwrap();
        assert_eq!(reply.reply_to.as_ref(), Some(&mention));
        assert_eq!(reply.agent, Some(workflow::identity(&who.id(), &sibling)));
        let final_ledger = rt.db.allowance("shared")?;
        assert_eq!(final_ledger.outstanding, held.outstanding);
        assert_eq!(final_ledger.pending_work, held.pending_work);
        assert_eq!((final_ledger.spent, final_ledger.billed_micros), (2, 0));
        assert_eq!(rt.db.account_usage("shared")?.tokens.calls, 3);
    }
    Ok(())
}

#[tokio::test]
async fn paginated_history_retains_direct_message_privacy() -> Result<()> {
    let root = tempfile::tempdir()?;
    let a = Store::open(root.path().join("a"), Identity::generate())?;
    let b = Store::open(root.path().join("b"), Identity::generate())?;
    let c = Store::open(root.path().join("c"), Identity::generate())?;
    let p = a.create(project())?;
    for peer in [&b, &c] {
        let invitation = a.invite(
            &p,
            Grant {
                device: peer.identity().device(),
                role: Role::Contributor,
                trusted: false,
                expires: 0,
            },
            600,
        )?;
        peer.join(&a.identity().id(), &invitation)?;
    }
    let secret = "My private route observation";
    let dm = a.identity().direct(&p, &b.identity().device(), secret)?;
    let private_id = a
        .append(
            &p,
            Action::Message {
                agent: None,
                channel: Channel::Direct(b.identity().id()),
                text: dm,
            },
        )?
        .hash();
    for index in 0..83 {
        a.append(
            &p,
            Action::Message {
                agent: None,
                channel: Channel::Project,
                text: format!("Public message {index}"),
            },
        )?;
    }
    for (peer, name) in [(&a, "owner"), (&b, "recipient"), (&c, "other")] {
        if name != "owner" {
            let charter = a.charter(&p)?;
            if peer.charter(&p)?.head() != charter.head() {
                peer.update(&p, &charter)?;
            }
            peer.ingest(&p, &a.records(&p, &a.record_ids(&p)?)?)?;
        }
        let home = root.path().join(name);
        std::fs::create_dir(&home)?;
        let rt = Runtime::new(peer.clone(), home, None)?;
        let recipient = if name == "owner" {
            b.identity().id()
        } else {
            a.identity().id()
        };
        let thread = |channel, before| Control::Thread {
            project: p.clone(),
            channel,
            before,
        };
        let direct = rt.control(thread(Channel::Direct(recipient), None)).await?;
        assert_eq!(direct.to_string().contains(secret), name != "other");
        assert_eq!(
            rt.dashboard(Some(&p))?.to_string().contains(secret),
            name != "other"
        );
        assert!(peer.search(&p, "observation", 1024)?.is_empty());
        let first = rt.control(thread(Channel::Project, None)).await?;
        assert_eq!(first["more"], true);
        assert_eq!(first["items"][0]["text"], "Public message 3");
        let earlier = rt
            .control(thread(
                Channel::Project,
                Some(first["items"][0]["id"].as_str().unwrap().to_owned()),
            ))
            .await?;
        assert_eq!(earlier["items"].as_array().unwrap().len(), 3);
        assert_eq!(earlier["more"], false);
        assert!(
            rt.control(thread(Channel::Project, Some(private_id.clone())))
                .await
                .is_err()
        );
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a signed local model and the inference sandbox"]
async fn local_benchmark_respects_grants_and_stays_private() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("d"), Identity::generate())?;
    let p = db.create(project())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let run = || Control::BenchmarkModel {
        review: false,
        project: p.clone(),
        binding: "local".into(),
    };
    assert!(rt.control(run()).await.is_err());
    start(&rt, &p, environment(root.path())?, &["classify"])?;
    let before = db.record_ids(&p)?;
    rt.control(run()).await?;
    assert!(rt.control(run()).await.is_err());
    tokio::time::timeout(Duration::from_secs(150), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await?;
    let dashboard = rt.dashboard(Some(&p))?;
    let bench = &dashboard["bindings"][0]["benchmark"];
    println!("Calibration report {bench}");
    assert_eq!(
        bench["passed"].as_array().unwrap().len() + bench["failed"].as_array().unwrap().len(),
        4
    );
    assert!(bench["generated"].as_u64().unwrap() > 0);
    assert_eq!(before, db.record_ids(&p)?);
    assert!(db.allowances()?.is_empty());
    rt.stop_local()?;
    assert!(rt.control(run()).await.is_err());
    let again = Runtime::new(db, root.path().into(), None)?;
    assert_eq!(
        &again.dashboard(Some(&p))?["bindings"][0]["benchmark"],
        bench
    );
    Ok(())
}

#[tokio::test]
async fn cancellation_only_affects_the_identified_enrollment() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), dir.path().into(), None)?;
    let p = db.create(project())?;
    let model = kithrail_inference::catalog()?.remove(0);
    let configuration = rt.state.lock().configuration.clone();
    let prior = configuration.child_token();
    let current = configuration.child_token();
    let id = {
        let setup = rt.start_install(&p, 2, &prior)?;
        setup.model(1, &model);
        setup.received(4096);
        ensure!(
            rt.start_install(&p, 1, &current).is_err(),
            "duplicate enrollment"
        );
        let item = rt.dashboard(Some(&p))?["installation"].clone();
        assert_eq!(item["total"], model.bytes);
        assert_eq!(item["received"], 4096);
        assert_eq!(item["phase"], "downloading");
        let id = item["id"].as_str().unwrap().to_owned();
        rt.control(Control::CancelInstall { id: id.clone() })
            .await?;
        ensure!(
            prior.is_cancelled() && !configuration.is_cancelled(),
            "cancellation affected other work"
        );
        id
    };
    assert!(rt.dashboard(Some(&p))?["installation"].is_null());
    let _next = rt.start_install(&p, 1, &current)?;
    assert!(rt.cancel_install(&id).is_err() && !current.is_cancelled());
    rt.stop_local()?;
    assert!(current.is_cancelled());
    Ok(())
}

#[tokio::test]
#[ignore = "explicit small public registry fetch and a real development guest"]
async fn pinned_crate_is_cached_and_cargo_runs_offline_in_fresh_guests() -> Result<()> {
    use std::fs;
    let root = tempfile::tempdir()?;
    let scratch = root.path().join("scratch");
    fs::create_dir(&scratch)?;
    let checkout = root.path().join("format");
    fs::create_dir_all(checkout.join("src"))?;
    fs::write(
        checkout.join("Cargo.toml"),
        "[package]\nname='format-code'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nitoa='=1.0.19'\n",
    )?;
    fs::write(
        checkout.join("Cargo.lock"),
        r#"version = 4
[[package]]
name = "format-code"
version = "0.1.0"
dependencies = ["itoa"]
[[package]]
name = "itoa"
version = "1.0.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4"
"#,
    )?;
    fs::write(
        checkout.join("src/lib.rs"),
        r#"#[test]fn passenger_code(){assert_eq!(itoa::Buffer::new().format(472),"472");}"#,
    )?;
    git(&checkout, &["init", "-qb", "main"])?;
    git(&checkout, &["add", "."])?;
    git(&checkout, &["commit", "-qm", "locked inputs"])?;
    let mut spec = ProjectSpec::observe("Transit", "Format passenger numbers");
    spec.repos.push(Repository {
        name: "format".into(),
        branch: "main".into(),
        remote: "local/format".into(),
        revision: git(&checkout, &["rev-parse", "HEAD"])?,
        inputs: vec!["Cargo.toml".into(), "Cargo.lock".into(), "src".into()],
        writable: vec!["src".into()],
        generated: vec![],
        excluded: vec![],
    });
    spec.toolchains.insert("rust".into(), "1.99.1".into());
    spec.checks.push(Check {
        name: "code".into(),
        repo: "format".into(),
        argv: vec!["cargo".into(), "test".into(), "--frozen".into()],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    });
    let db = Store::open(root.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let project = db.create(spec.clone())?;
    let before = db.record_ids(&project)?;
    let mut a = Assignment::new(spec.clone());
    a.roots.insert("format".into(), checkout.clone());
    let mut vm = environment(&scratch)?;
    vm.limits.memory_mib = 1024;
    rt.configure(Settings {
        vm: Some(vm.clone()),
        projects: Map::from([(project.clone(), a)]),
        ..Default::default()
    })?;
    let v = db.view(&project)?;
    let locks = vec!["format/Cargo.lock".into()];
    let plan = rt.inspect_cargo(&v, &locks).await?;
    let id = plan["id"].as_str().unwrap();
    assert_eq!(plan["cached"], 0);
    assert!(rt.prepare_cargo(&v, &locks, id, 0).await.is_err());
    assert!(rt.prepare_cargo(&v, &locks, "wrong", 1).await.is_err());
    let result = rt.prepare_cargo(&v, &locks, id, 1).await?;
    println!(
        "Approved index and archive downloaded in {} bytes",
        result["downloaded"]
    );
    assert!(result["downloaded"].as_u64().unwrap() <= 1048576);
    assert_eq!(rt.prepare_cargo(&v, &locks, id, 0).await?["downloaded"], 0);
    let tree = rt.tree(&v).await?;
    for _ in 0..2 {
        let mut guest = kithrail_isolation::Session::boot(&vm, CancellationToken::new()).await?;
        rt.materialize(&mut guest, &v, &tree).await?;
        let report = guest.reports(&spec, "sample").await?.pop().unwrap();
        println!("{} {}", report.stdout, report.stderr);
        report.verify(&spec, "sample")?;
        assert!(report.stdout.contains("passenger_code ... ok"));
        guest.finish().await?;
    }
    assert!(rt.remove_cargo(&project, "wrong").is_err());
    rt.remove_cargo(&project, id)?;
    assert_eq!(db.package_usage()?, 0);
    assert_eq!(db.record_ids(&project)?, before);
    assert!(!checkout.join("target").exists());
    Ok(())
}

#[tokio::test]
async fn contributor_can_propose_but_cannot_enroll_or_execute_even_after_downgrade() -> Result<()> {
    let root = tempfile::tempdir()?;
    let author = Store::open(root.path().join("owner.db"), Identity::generate())?;
    let other = Store::open(root.path().join("other.db"), Identity::generate())?;
    let dir = root.path().join("workspace");
    std::fs::create_dir(&dir)?;
    let p = author.create(project())?;
    let g = Grant {
        device: other.identity().device(),
        role: Role::Contributor,
        trusted: false,
        expires: 0,
    };
    assert!(
        author
            .invite(
                &p,
                Grant {
                    trusted: true,
                    ..g.clone()
                },
                600
            )
            .is_err()
    );
    let invite = author.invite(&p, g.clone(), 600)?;
    other.join(&author.identity().id(), &invite)?;
    other.ingest(&p, &author.records(&p, &author.record_ids(&p)?)?)?;
    let rt = Runtime::new(other.clone(), dir, None)?;
    let setup = || Control::SetupEnvironment {
        expected_limits: None,
        while_active: None,
        project: p.clone(),
        roots: Default::default(),
        approved_spec: digest(&project()),
        validation: false,
        replicated: false,
    };
    let error = rt.control(setup()).await.unwrap_err().to_string();
    assert!(error.contains("execution node"), "{error}");
    assert!(discovery_agent(&other, &p).is_err());
    other.append(
        &p,
        Action::Objective {
            id: "idea".into(),
            title: "Add a station map".into(),
            priority: Priority::Improvement,
            revision: 1,
        },
    )?;
    other.append(
        &p,
        Action::Message {
            channel: Channel::Project,
            agent: None,
            text: "The map needs station labels".into(),
        },
    )?;
    assert!(other.append(&p, Action::Pause { paused: true }).is_err());
    author.ingest(&p, &other.records(&p, &other.record_ids(&p)?)?)?;
    author.invite(
        &p,
        Grant {
            role: Role::Executor,
            ..g.clone()
        },
        600,
    )?;
    other.update(&p, &author.charter(&p)?)?;
    let agent = discovery_agent(&other, &p)?;
    let mut settings = rt.settings();
    settings
        .projects
        .insert(p.clone(), Assignment::new(project()));
    settings
        .bindings
        .insert("local".into(), local(&p, &["discover", "assist"]));
    settings.contribution = enabled();
    rt.configure(settings)?;
    author.ingest(&p, &other.records(&p, &other.record_ids(&p)?)?)?;
    author.invite(&p, g, 600)?;
    other.update(&p, &author.charter(&p)?)?;
    let current = other.view(&p)?;
    assert!(current.agents.contains_key(&agent));
    assert!(discovery_agent(&other, &p).is_err());
    assert!(rt.control(setup()).await.is_err());
    let job = Job {
        project: p.clone(),
        key: "blocked".into(),
        spec: digest(&current.spec),
        epoch: current.epoch,
        start: now(),
        agent: None,
        task: None,
        op: Operation::Baseline,
        provider: None,
        token: rt.stop.child_token(),
    };
    assert!(
        rt.permitted(&job, &current)
            .unwrap_err()
            .to_string()
            .contains("execution node")
    );
    assert!(current.objectives.contains_key("idea"));
    Ok(())
}

struct PendingUse(Binding);
#[async_trait]
impl Provider for PendingUse {
    fn binding(&self) -> &Binding {
        &self.0
    }
    async fn generate(
        &self,
        _: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion> {
        stream(Update::Dispatched);
        token.cancelled().await;
        bail!("fixture cancelled")
    }
}

#[tokio::test]
async fn expired_membership_and_local_budget_interrupt_work_without_releasing_holds() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let mut spec = project();
    spec.allowed_providers.insert("claude".into());
    let owner = Store::open(root.path().join("owner"), Identity::generate())?;
    let peer = Store::open(root.path().join("peer"), Identity::generate())?;
    let p = owner.create(spec.clone())?;
    let end = now() + 3;
    let token = owner.invite(
        &p,
        Grant {
            device: peer.identity().device(),
            role: Role::Executor,
            trusted: false,
            expires: end,
        },
        300,
    )?;
    peer.join(&owner.identity().id(), &token)?;
    peer.ingest(&p, &owner.records(&p, &owner.record_ids(&p)?)?)?;
    assert!(!owner.expire_grants(&p)?);
    let run = |db: Store, expires: u64| -> Result<_> {
        let path = root.path().join(db.identity().id());
        std::fs::create_dir(&path)?;
        let rt = Runtime::new(db.clone(), path, None)?;
        let mut b = local(&p, &["assist"]);
        b.endpoint = Endpoint::Claude;
        b.family = "Claude".into();
        b.model = "fixture".into();
        b.id = "test".into();
        b.payment = Payment::HardCap {
            account: "fixture".into(),
            non_reloading: true,
            calls_per_statement: 1,
            ceiling_micros: 900,
            expires,
        };
        db.configure_allowance(
            "fixture",
            kithrail_store::Allowance {
                capacity: 30,
                cap_micros: 1000,
                ..Default::default()
            },
        )?;
        rt.configure(Settings {
            bindings: Map::from([(b.id.clone(), b.clone())]),
            projects: Map::from([(p.clone(), Assignment::new(spec.clone()))]),
            contribution: enabled(),
            ..Default::default()
        })?;
        rt.state.lock().health = Health {
            free_mib: 8200,
            total_mib: 16384,
            on_ac: Some(true),
            ..Default::default()
        };
        let job = Job {
            key: "connect".into(),
            project: p.clone(),
            agent: Some(workflow::identity(&db.identity().id(), &b)),
            task: None,
            spec: digest(&spec),
            epoch: db.view(&p)?.epoch,
            start: now(),
            op: Operation::Connect,
            provider: Some(Arc::new(PendingUse(b))),
            token: CancellationToken::new(),
        };
        Ok(async move {
            let outcome = tokio::time::timeout(Duration::from_secs(6), rt.perform(&job)).await?;
            ensure!(
                job.token.is_cancelled() && outcome.is_err(),
                "the worker ran past its grant"
            );
            let ledger = db.allowance("fixture")?;
            assert_eq!(ledger.outstanding.len(), 1);
            assert_eq!(ledger.outstanding.values().next().unwrap().micros, 900);
            Ok::<_, anyhow::Error>(())
        })
    };
    tokio::try_join!(run(owner.clone(), end)?, run(peer.clone(), end + 3600)?)?;
    assert!(now() >= end);
    assert!(!peer.expire_grants(&p)?);
    let old = owner.charter(&p)?;
    assert!(owner.expire_grants(&p)?);
    assert!(!owner.expire_grants(&p)?);
    let new = owner.charter(&p)?;
    assert_ne!(new.current().key_digest, old.current().key_digest);
    assert!(!new.envelopes.contains_key(&peer.identity().id()));
    assert!(new.keys(peer.identity()).is_err());
    assert!(new.keys(owner.identity()).is_ok());
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local Qwen worker sandbox and bundled weights"]
async fn reader_ready_documents() -> Result<()> {
    let Endpoint::Local { worker: config } = local("notices", &["draft"]).endpoint else {
        unreachable!()
    };
    let cancel = CancellationToken::new();
    let mut worker = kithrail_inference::Worker::launch(&config, &cancel).await?;
    let objective = "Write a short station notice for the Sunrise express train from Alder station to Birch station.\nWrite a short station notice for the Moonrise express train from Birch station to Cedar station.\nThen write a combined passenger guide naming both trains and all three stations from the two approved notices.";
    let spec = ProjectSpec::observe(
        "Valley express",
        "Write clear, accurate passenger information for a railway.",
    );
    let plan = prompts::rule_plan(objective, &prompts::rules(objective), &spec)?;
    assert_eq!(plan.len(), 3);
    let mut previous = vec![];
    for (i, t) in plan.iter().enumerate() {
        let mut data = json!({"task":t,"vision":spec.vision,"objective":objective});
        if !t.depends.is_empty() {
            data["accepted_prerequisites"] = json!(previous);
        }
        let mut text = String::new();
        for _ in 0..2 {
            let prompt = prompts::draft(&data, 2048, true);
            let reply = worker.generate(&prompt, &cancel).await?;
            let document = serde_json::from_str::<prompts::Draft>(&reply.text)?.document;
            println!("{} {document}", t.key);
            if let Some(reason) = prompts::document_problem(t, objective, &document) {
                data["rewrite"] = json!(reason);
            } else {
                text = document;
                break;
            }
        }
        let lower = text.to_lowercase();
        let required: &[&str] = match i {
            0 => &["sunrise", "alder", "birch"],
            1 => &["moonrise", "birch", "cedar"],
            _ => &["sunrise", "moonrise", "alder", "birch", "cedar"],
        };
        ensure!(
            !lower.chars().any(|c| c.is_numeric()) && !lower.contains("midland"),
            "unsupported details in notice"
        );
        ensure!(
            required.iter().all(|name| lower.contains(name)),
            "missing a route name or restated the assignment"
        );
        ensure!(
            !lower.contains("a short station notice")
                && !lower.contains("combined passenger guide naming"),
            "assignment returned as deliverable"
        );
        ensure!(
            !(i == 0 && lower.contains("moonrise") || i == 1 && lower.contains("sunrise")),
            "mixed routes"
        );
        previous.push(json!({"step":t.key,"accepted":&digest(&text)[..12],"result":text}));
    }
    worker.stop().await;
    Ok(())
}

#[tokio::test]
#[ignore = "requires the restricted local worker and Qwen3 4B"]
async fn broad_planning_probe() -> Result<()> {
    // Keep the prompt synthetic. This probe prints the worker response on
    // failure and does not consult any profile, repository or account.
    let token = CancellationToken::new();
    let config = WorkerConfig {
        imported: None,
        executable: std::env::var("KITHRAIL_WORKER")?.into(),
        weights: std::env::var("KITHRAIL_PLANNER")?.into(),
        model: "qwen3-4b-q4".into(),
        threads: 4,
        gpu: false,
    };
    let mut worker = kithrail_inference::Worker::launch(&config, &token).await?;
    let spec = ProjectSpec::observe(
        "Railways",
        "A practical passenger handbook for a small valley railway.",
    );
    let title = "Produce a rider information pack for the valley railway. The bicycle policy and the accessible boarding instructions are independent sections with one practical example each. A final trip guide must use both sections.";
    let data = json!({"project":spec.name,"vision":spec.vision,"objective":title,
        "repositories":[],"memory":[],"source":{"files":[],"omitted":0,"used":0},"paths":[],"tools":[],"checks":[]});
    let prompt = prompts::plan(title, &data, 3072);
    let result = worker.generate(&prompt, &token).await;
    worker.stop().await;
    let result = result?;
    let inspect = || println!("Synthetic planner response {}", result.text);
    let parsed = prompts::parse_plan(title, &result.text, &prompts::rules(title), &spec);
    if parsed.is_err() {
        inspect();
    }
    let (tasks, _, _) = parsed?;
    let independent = tasks
        .iter()
        .filter(|w| w.depends.is_empty())
        .map(|w| w.key.as_str())
        .collect::<Vec<_>>();
    if independent.len() < 2
        || !tasks.iter().any(|w| {
            w.depends
                .iter()
                .filter(|s| independent.contains(&s.as_str()))
                .count()
                >= 2
        })
    {
        inspect();
        anyhow::bail!("expected a parallel plan followed by synthesis")
    }
    Ok(())
}

#[tokio::test]
async fn board_uses_deterministic_claim_and_candidate_selection() -> Result<()> {
    candidate_selection(false)?;
    candidate_selection(true)
}

fn candidate_selection(high_risk: bool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("board"), Identity::generate())?;
    let p = db.create(project())?;
    let validator = if high_risk {
        let home = root.path().join("other");
        std::fs::create_dir(&home)?;
        let peer = Store::open(home.join("state.db"), Identity::generate())?;
        let invite = db.invite(
            &p,
            Grant {
                device: peer.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            600,
        )?;
        peer.join(&db.identity().id(), &invite)?;
        Some(Runtime::new(peer, home, None)?)
    } else {
        None
    };
    let author = prompts::agent(
        &local(&p, &["implement", "draft"]),
        &db.identity().id(),
        Profile {
            personality: None,
            name: "Fixture Worker".into(),
            presentation: "neutral".into(),
            avatar: Avatar::default(),
        },
    )?;
    db.append(
        &p,
        Action::Profile {
            agent: author.clone(),
        },
    )?;
    let text = if high_risk {
        "Describe the database migration for the station route"
    } else {
        "Describe the route between the two stations"
    };
    db.append(
        &p,
        Action::Objective {
            id: "station".into(),
            title: text.into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    db.append(
        &p,
        Action::Plan {
            objective: "station".into(),
            revision: 1,
            tasks: prompts::rule_plan(text, &prompts::rules(text), &project())?,
        },
    )?;
    let task = db.view(&p)?.tasks.keys().next().unwrap().clone();
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    for (attempt, score) in [("a-lower", 12000), ("z-higher", 22000)] {
        db.append(
            &p,
            Action::Claim {
                basis: None,
                task: task.clone(),
                attempt: attempt.into(),
                agent: author.id(),
                score,
                until: now() + 300,
            },
        )?;
    }
    let status = || rt.dashboard(Some(&p));
    assert_eq!(status()?["active_attempts"][&task], "z-higher");
    db.append(
        &p,
        Action::Start {
            attempt: "a-lower".into(),
        },
    )?;
    assert_eq!(status()?["active_attempts"][&task], "a-lower");
    db.append(
        &p,
        Action::Start {
            attempt: "z-higher".into(),
        },
    )?;
    assert_eq!(status()?["active_attempts"][&task], "z-higher");
    let data = b"Completed route description";
    let artifact = blake3::hash(data).to_hex().to_string();
    db.append(
        &p,
        Action::Submit {
            rebased_from: None,
            attempt: "z-higher".into(),
            artifact,
            changes: Default::default(),
            coauthors: Default::default(),
            usage: Usage::default(),
        },
    )?;
    let value = status()?;
    let candidate = value["preferred_candidates"][&task].as_str().unwrap();
    feedback::corrective_context(&rt, db.view(&p)?, candidate)?;
    assert_eq!(
        value["pending_evidence"][candidate],
        json!([blake3::hash(data).to_hex().to_string()])
    );
    db.put(&p, data)?;
    assert!(status()?["pending_evidence"][candidate].is_null());
    assert_eq!(value["states"][&task], "validation");
    assert!(value["active_attempts"][&task].is_null());
    assert_eq!(
        value["preferred_candidates"][&task],
        value["view"]["attempts"]["z-higher"]["result"]
    );
    // A signed check must not count as available evidence until its
    // separately transferred bytes have arrived and passed verification.
    let report = b"this is not a valid scope proof";
    let proof = blake3::hash(report).to_hex().to_string();
    let queue = &value["validation_queue"][candidate];
    assert_eq!(queue["needs_another_device"], high_risk);
    assert_eq!(queue["remote"], usize::from(high_risk));
    assert_eq!(queue["remote_online"], 0);
    if let Some(peer) = validator {
        peer.db.ingest(&p, &db.records(&p, &db.record_ids(&p)?)?)?;
        let other = peer.dashboard(Some(&p))?;
        let validation = &other["validation_queue"][candidate];
        assert_eq!(validation["needs_another_device"], false);
        assert_eq!(validation["remote"], 0);
        assert_eq!(
            validation["reason"],
            "Review the current project setup on this computer"
        );
    }
    let attempt = db.append(
        &p,
        Action::Validate {
            candidate: candidate.into(),
            checks: vec![Finding {
                failure: None,
                check: "scope".into(),
                passed: true,
                proof: proof.clone(),
            }],
        },
    );
    if high_risk {
        assert!(
            queue["reason"]
                .as_str()
                .unwrap()
                .contains("different trusted device")
        );
        assert!(attempt.is_err());
        assert_eq!(status()?["gates"][candidate], "tests");
        return Ok(());
    }
    attempt?;
    assert!(status()?["validation_queue"][candidate].is_null());
    let v = db.view(&p)?;
    let c = &v.candidates[candidate];
    assert_eq!(status()?["pending_evidence"][candidate], json!([proof]));
    assert!(!workflow::Inputs::local(&db, &v)?.candidate(&v, c));
    assert!(
        rt.verify(&v, c)
            .unwrap_err()
            .to_string()
            .contains("synchronize")
    );
    db.put(&p, report)?;
    assert!(workflow::Inputs::local(&db, &v)?.candidate(&v, c));
    assert!(status()?["pending_evidence"][candidate].is_null());
    assert!(
        rt.verify(&v, c).is_err(),
        "invalid contents cannot count as evidence"
    );
    db.append(
        &p,
        Action::Objective {
            id: "station".into(),
            title: "Revise the station list".into(),
            priority: Priority::Directed,
            revision: 2,
        },
    )?;
    let revised = status()?;
    assert_eq!(revised["states"][&task], "superseded");
    assert!(
        revised["active_attempts"][&task].is_null()
            && revised["preferred_candidates"][&task].is_null()
    );
    Ok(())
}

fn route_checkout(dir: &Path) -> Result<(PathBuf, ProjectSpec)> {
    let repo = dir.join("checkout");
    std::fs::create_dir_all(repo.join("src"))?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    for route in ["east", "west"] {
        std::fs::write(repo.join(format!("src/{route}.sh")), "echo eight\n")?;
    }
    git(&repo, &["add", "src"])?;
    git(&repo, &["commit", "-qm", "initial timetable"])?;
    let mut spec = ProjectSpec::observe("Concurrent arrivals", "Open both rail services at six.");
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "fixture/demo".into(),
        branch: "main".into(),
        revision: git(&repo, &["rev-parse", "HEAD"])?,
        inputs: vec!["src".into()],
        excluded: vec![],
        writable: vec!["src".into()],
        generated: vec![],
    });
    let check = r#"e=$(sh src/east.sh); w=$(sh src/west.sh); echo "$e $w"; [ "$e" = six ] || [ "$w" = six ]"#;
    spec.checks.push(Check {
        name: "arrivals".into(),
        repo: "demo".into(),
        argv: vec!["/bin/sh".into(), "-ec".into(), check.into()],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    });
    Ok((repo, spec))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a real disposable guest and a private Git fixture"]
async fn parallel_edits_are_rechecked_after_one_lands() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (repo, spec) = route_checkout(tmp.path())?;
    let home = tmp.path().join("node");
    std::fs::create_dir(&home)?;
    let rt = Runtime::new(
        Store::open(home.join("db"), Identity::generate())?,
        home,
        None,
    )?;
    let p = rt.db.create(spec.clone())?;
    let mut assignment = Assignment::new(spec).with_validation();
    assignment.roots.insert("demo".into(), repo.clone());
    let mut config = Settings {
        vm: Some(environment(&rt.home)?),
        contribution: enabled(),
        projects: Map::from([(p.clone(), assignment)]),
        ..Default::default()
    };
    for (i, model) in kithrail_inference::catalog()?
        .into_iter()
        .take(3)
        .enumerate()
    {
        let mut binding = local(&p, if i == 0 { &["implement"] } else { &["review"] });
        binding.id = format!("model{i}");
        binding.model = model.name.clone();
        binding.family = model.family;
        let Endpoint::Local { worker } = &mut binding.endpoint else {
            unreachable!()
        };
        worker.model = model.name;
        config.bindings.insert(binding.id.clone(), binding);
    }
    rt.configure(config.clone())?;
    for (id, binding) in config.bindings {
        rt.state.lock().adapters.insert(
            id,
            Arc::new(Scripted {
                name: "Worker".into(),
                binding,
            }),
        );
    }
    rt.event(
        &p,
        Action::Objective {
            id: "routes".into(),
            title: "Open both routes at six".into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    rt.event(
        &p,
        Action::Plan {
            objective: "routes".into(),
            revision: 1,
            tasks: ["east", "west"]
                .into_iter()
                .map(|k| Work {
                    key: k.into(),
                    domain: "code".into(),
                    title: format!("Open the {k} route earlier"),
                    criteria: vec![format!("The {k} train opens at six")],
                    depends: vec![],
                    risk: Risk::Routine,
                    needs: Needs::default(),
                })
                .collect(),
        },
    )?;
    let first = task_id("routes", 1, "east");
    let other = task_id("routes", 1, "west");
    let run = tokio::spawn(rt.clone().run());
    let test = tokio::time::timeout(Duration::from_secs(150), async {
        let mut previous = None;
        let mut last = String::new();
        loop {
            let view = rt.db.view(&p)?;
            let states = format!(
                "{:?}",
                view.tasks
                    .values()
                    .map(|t| (&t.work.key, view.state(t, now())))
                    .collect::<Vec<_>>()
            );
            if states != last {
                println!("{states}");
                last = states;
            }
            ensure!(
                !view.tasks.values().any(|t| t.question.is_some()),
                "unexpected human intervention"
            );
            if let (None, Some(east), Some(west)) =
                (&previous, view.winner(&first), view.winner(&other))
            {
                rt.verify(&view, east)?;
                rt.verify(&view, west)?;
                let separate = rt.outcome(&p, Some("routes"), None)?;
                assert_eq!(separate["page_counts"]["verified_proposals"], 2);
                assert_eq!(separate["status"], "separate_proposals");
                let change = rt.load_change(&view, east)?;
                std::fs::write(
                    repo.join("src/east.sh"),
                    change.changes[0].bytes()?.unwrap(),
                )?;
                git(&repo, &["add", "src/east.sh"])?;
                git(&repo, &["commit", "-qm", "east goes first"])?;
                let action = |expected| Control::Adoption {
                    project: p.clone(),
                    candidate: east.id.clone(),
                    expected,
                };
                let check = rt.control(action(None)).await?;
                rt.control(action(Some(serde_json::from_value(
                    check["commits"].clone(),
                )?)))
                .await?;
                previous = Some(west.id.clone());
            } else if let (Some(prior), Some(updated)) = (&previous, view.winner(&other)) {
                let old = &view.candidates[prior];
                assert_eq!(old.gate(view.epoch, &view.spec), Gate::Stale);
                assert_eq!(updated.rebased_from.as_ref(), previous.as_ref());
                assert_ne!(updated.artifact, old.artifact);
                assert_eq!(updated.authors, old.authors);
                assert_eq!(updated.reviews.len(), 2);
                assert_eq!(view.candidates.len(), 3);
                assert_eq!(view.attempts[&updated.attempt].usage.input, 0);
                assert!(view.attempts[&old.attempt].usage.input > 0);
                let proofs = |c: &Candidate| {
                    c.checks
                        .iter()
                        .chain(c.reviews.values().flat_map(|r| r.reruns.iter()))
                        .map(|f| f.proof.clone())
                        .collect::<std::collections::BTreeSet<_>>()
                };
                let fresh = proofs(updated);
                assert_eq!(fresh.len(), 3);
                assert!(fresh.is_disjoint(&proofs(old)));
                for id in fresh {
                    let report: kithrail_isolation::Report =
                        serde_json::from_slice(&rt.db.get(&p, &id)?)?;
                    assert_eq!(report.stdout.trim(), "six six");
                }
                rt.verify(&view, updated)?;
                let change = rt.load_change(&view, updated)?;
                assert_eq!(change.bases["demo"], git(&repo, &["rev-parse", "HEAD"])?);
                assert_eq!(std::fs::read(repo.join("src/west.sh"))?, b"echo eight\n");
                rt.db.rebuild(&p)?;
                assert_eq!(digest(&rt.db.view(&p)?), digest(&view));
                let combined = rt.outcome(&p, Some("routes"), None)?;
                assert_eq!(combined["page_counts"]["integrated"], 1, "{combined}");
                assert_eq!(combined["page_counts"]["verified_proposals"], 1);
                assert_eq!(combined["status"], "verified_proposal");

                std::fs::write(
                    repo.join("src/west.sh"),
                    change.changes[0].bytes()?.unwrap(),
                )?;
                git(&repo, &["add", "src/west.sh"])?;
                git(&repo, &["commit", "-qm", "west follows east"])?;
                let action = |expected| Control::Adoption {
                    project: p.clone(),
                    candidate: updated.id.clone(),
                    expected,
                };
                let check = rt.control(action(None)).await?;
                rt.control(action(Some(serde_json::from_value(
                    check["commits"].clone(),
                )?)))
                .await?;
                let landed = rt.outcome(&p, Some("routes"), None)?;
                assert_eq!(landed["status"], "integrated", "{landed}");
                assert_eq!(landed["page_counts"]["integrated"], 2);
                assert_eq!(landed["deployment"], "unobserved");
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await;
    rt.stop.cancel();
    run.await??;
    if !matches!(test, Ok(Ok(()))) {
        eprintln!("{:?}", rt.state.lock().feed);
    }
    test??;
    Ok(())
}

#[tokio::test]
async fn missing_gpu_telemetry_suspends_only_the_accelerated_worker() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let rt = Runtime::new(
        Store::open(dir.path().join("db"), Identity::generate())?,
        dir.path().into(),
        None,
    )?;
    let policy = Contribution {
        enabled: true,
        idle_seconds: 0,
        ..Default::default()
    };
    let mut health = Health {
        on_ac: Some(true),
        free_mib: 12_000,
        total_mib: 16_000,
        cores: 8,
        ..Default::default()
    };
    let mut tokens = vec![];
    for gpu in [false, true] {
        let mut binding = local("rail", &["implement"]);
        binding.id = if gpu { "accel" } else { "cpu" }.into();
        if let Endpoint::Local { worker } = &mut binding.endpoint {
            worker.gpu = gpu;
        }
        let adapter = Arc::new(kithrail_providers::Adapter::new(binding.clone())?);
        let job = Job {
            project: "rail".into(),
            key: binding.id.clone(),
            agent: None,
            task: None,
            spec: "test".into(),
            epoch: 1,
            start: now(),
            op: Operation::Connect,
            token: CancellationToken::new(),
            provider: Some(adapter.clone()),
        };
        assert_eq!(job.blocked(&policy, &health, now()).is_some(), gpu);
        assert!(
            job.blocked(
                &Contribution {
                    max_gpu_percent: 100,
                    ..policy.clone()
                },
                &health,
                now()
            )
            .is_none()
        );
        tokens.push(job.token.clone());
        let mut state = rt.state.lock();
        state.settings.contribution = policy.clone();
        state.adapters.insert(binding.id, adapter);
        state.jobs.insert(job.key.clone(), job);
    }
    health.gpu_pct = Some(10);
    assert!(rt.pressure(health.clone()).is_empty());
    assert!(tokens.iter().all(|token| !token.is_cancelled()));
    health.gpu_incomplete = true;
    let unload = rt.pressure(health.clone());
    assert_eq!(unload.len(), 1);
    assert_eq!(unload[0].binding().id, "accel");
    assert!(tokens[1].is_cancelled() && !tokens[0].is_cancelled());
    health.gpu_incomplete = false;
    assert!(rt.pressure(health).is_empty());
    assert!(rt.state.lock().jobs["accel"].token.is_cancelled());
    Ok(())
}

#[tokio::test]
async fn cpu_interruption_changes_the_next_load_once_per_attempt() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let rt = Runtime::new(
        Store::open(dir.path().join("db"), Identity::generate())?,
        dir.path().into(),
        None,
    )?;
    let mut config = local("rail", &["implement"]);
    if let Endpoint::Local { worker } = &mut config.endpoint {
        worker.gpu = false;
    }
    let cpu = Arc::new(kithrail_providers::Adapter::new(config.clone())?);
    if let Endpoint::Local { worker } = &mut config.endpoint {
        worker.gpu = true;
    }
    config.id = "gpu".into();
    let gpu = Arc::new(kithrail_providers::Adapter::new(config)?);
    {
        let mut state = rt.state.lock();
        state.settings.contribution = Contribution {
            enabled: true,
            ..Default::default()
        };
        state.adapters.insert("local".into(), cpu.clone());
        state.adapters.insert("gpu".into(), gpu.clone());
    }
    let launch = || {
        let token = CancellationToken::new();
        let job = Job {
            project: "rail".into(),
            key: "local".into(),
            agent: None,
            task: None,
            spec: "test".into(),
            epoch: 1,
            start: now(),
            op: Operation::Connect,
            token: token.clone(),
            provider: Some(cpu.clone()),
        };
        rt.state.lock().jobs.insert(job.key.clone(), job);
        token
    };
    let sample = |pct, idle| Health {
        on_ac: Some(true),
        free_mib: 12000,
        total_mib: 16000,
        cores: 8,
        cpu_pct: pct,
        gpu_pct: Some(5),
        idle_secs: Some(idle),
        ..Default::default()
    };
    let first = launch();
    rt.pressure(sample(20, 0));
    assert!(first.is_cancelled());
    assert_eq!(cpu.retry_threads(), None);
    let rank = |binding: &str, at| workflow::connection_rank(&rt.state.lock().retry, binding, at);
    assert_eq!(
        rank("local", now()),
        DispatchRank::Connect,
        "returning to the keyboard is not a load failure"
    );
    let second = launch();
    assert_eq!(rt.pressure(sample(85, 700)).len(), 2);
    assert!(second.is_cancelled());
    for _ in 0..6 {
        rt.pressure(sample(92, 710));
    }
    assert_eq!(cpu.retry_threads(), Some(2));
    assert_eq!(gpu.retry_threads(), None);
    assert_eq!(rank("local", now()), DispatchRank::RetryConnection);
    assert_eq!(rank("gpu", now()), DispatchRank::Connect);
    assert_eq!(rank("local", now() + 121), DispatchRank::Connect);
    assert_eq!(rt.state.lock().retry.len(), 1);
    rt.pressure(sample(10, 720));
    assert!(rt.state.lock().health.cpu_pressure.is_some());
    // Simulate the next attempt after the monitor's quiet interval.
    rt.state.lock().health.cpu_pressure = None;
    let third = launch();
    assert!(rt.pressure(sample(10, 740)).is_empty());
    assert!(!third.is_cancelled());
    rt.pressure(sample(86, 750));
    assert!(third.is_cancelled());
    assert_eq!(cpu.retry_threads(), Some(1));
    assert!(matches!(&cpu.binding().endpoint,Endpoint::Local{worker} if worker.threads==4));
    Ok(())
}

#[tokio::test]
async fn memory_recovery_allows_a_different_model_before_reloading_the_first() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let rt = Runtime::new(
        Store::open(dir.path().join("db"), Identity::generate())?,
        dir.path().into(),
        None,
    )?;
    let settings = Contribution {
        enabled: true,
        idle_seconds: 0,
        ..Default::default()
    };
    let cpu = Arc::new(kithrail_providers::Adapter::new(local(
        "rail",
        &["review"],
    ))?);
    let token = CancellationToken::new();
    {
        let mut state = rt.state.lock();
        state.settings.contribution = settings.clone();
        state.adapters.insert("local".into(), cpu.clone());
        state
            .settings
            .bindings
            .insert("local".into(), cpu.binding().clone());
        let job = Job {
            project: "rail".into(),
            key: "rail/connect/local".into(),
            agent: None,
            task: None,
            spec: "test".into(),
            epoch: 1,
            start: now(),
            op: Operation::Connect,
            token: token.clone(),
            provider: Some(cpu),
        };
        state.progress.insert(
            job.key.clone(),
            Progress {
                phase: Some("Preparing local model"),
                ..Default::default()
            },
        );
        state.jobs.insert(job.key.clone(), job);
    }
    let at = now();
    let sample = Health {
        on_ac: Some(true),
        total_mib: 16000,
        free_mib: 8000,
        memory_pressure: true,
        ..Default::default()
    };
    assert_eq!(rt.pressure(sample.clone()).len(), 1);
    assert!(token.is_cancelled());
    let until = rt.state.lock().retry["provider/local"];
    assert!(until >= at + 90);
    rt.pressure(sample.clone());
    {
        let mut state = rt.state.lock();
        assert_eq!(state.retry["provider/local"], until);
        assert_eq!(state.retry.len(), 2);
        assert_eq!(
            workflow::connection_rank(&state.retry, "local", until),
            DispatchRank::RetryConnection
        );
        assert_eq!(
            workflow::connection_rank(&state.retry, "local", until + 120),
            DispatchRank::Connect
        );
        // A shorter worker timeout racing the sensor cannot undo its hold.
        state.defer_local_model("local", until - 15, true);
        assert_eq!(state.retry["provider/local"], until);
        assert_eq!(state.retry["interrupted-connect/local"], until + 120);
        state.defer_local_model("other", until, false);
        assert_eq!(
            workflow::connection_rank(&state.retry, "other", until),
            DispatchRank::Connect
        );
        assert_eq!(state.feed.len(), 1);
        state.jobs.clear();
        state.progress.clear();
    }
    let mut clear = sample;
    clear.memory_pressure = false;
    rt.pressure(clear.clone());
    assert!(
        settings
            .blocked(&rt.state.lock().health, now(), false)
            .is_some()
    );
    let when = rt.state.lock().health.last_memory_warning.unwrap().0;
    clear.track_pressure(
        &rt.state.lock().health,
        &settings,
        when + Duration::from_secs(16),
    );
    assert_eq!(settings.blocked(&clear, now(), true), None);
    rt.state.lock().health = clear;
    let d = rt.dashboard(None)?;
    assert_eq!(d["bindings"][0]["retry_at"], until);
    assert!(d["blocked"].is_null());
    Ok(())
}

#[tokio::test]
async fn local_revision_preview_preserves_scope_and_rechecks_all_branches() -> Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let rt = Runtime::new(
        Store::open(tmp.path().join("db"), Identity::generate())?,
        tmp.path().to_owned(),
        None,
    )?;
    let mut spec = ProjectSpec::observe("Routes", "Connect places");
    let mut roots = Map::new();
    for name in ["routes", "stops"] {
        let root = tmp.path().join(name);
        fs::create_dir_all(root.join("src"))?;
        git(&root, &["init", "-q", "-b", "main"])?;
        fs::write(root.join("src/route"), "old")?;
        fs::write(root.join("src/unused"), "unchanged")?;
        git(&root, &["add", "src"])?;
        git(&root, &["commit", "-qm", "initial"])?;
        spec.repos.push(Repository {
            name: name.into(),
            remote: format!("fixture/{name}"),
            branch: "main".into(),
            revision: git(&root, &["rev-parse", "HEAD"])?,
            inputs: vec!["src".into()],
            excluded: vec!["src/private".into()],
            writable: vec!["src".into()],
            generated: vec![],
        });
        roots.insert(name.to_owned(), root);
    }
    let project = rt.db.create(spec.clone())?;
    let inspect = |offset| Control::InspectRevisions {
        project: project.clone(),
        spec: digest(&spec),
        offset,
    };
    let apply = |v: &Value| Control::UpdateRevisions {
        project: project.clone(),
        spec: digest(&spec),
        expected: v["id"].as_str().unwrap().to_owned(),
    };
    assert!(rt.control(inspect(0)).await.is_err());
    rt.enable_assignment(&project, roots.clone(), false)?;
    let initial = rt.control(inspect(0)).await?;
    assert_eq!(initial["page"]["heads"], json!([]));
    assert!(rt.control(apply(&initial)).await.is_err());
    let root = &roots["routes"];
    fs::write(root.join("src/route"), "new")?;
    fs::remove_file(root.join("src/unused"))?;
    for i in 0..70 {
        fs::write(root.join(format!("src/stop{i:02}")), "station")?;
    }
    fs::write(root.join("src/.env"), "hidden")?;
    fs::write(root.join("src/private"), "hidden")?;
    fs::write(root.join("unrelated"), "hidden")?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-qm", "new inputs"])?;
    fs::write(root.join("src/route"), "uncommitted")?;
    let first = rt.control(inspect(0)).await?;
    let next = rt.control(inspect(64)).await?;
    assert_eq!(first["id"], next["id"]);
    assert_eq!(first["page"]["added"], 70);
    assert_eq!(first["page"]["modified"], 1);
    assert_eq!(first["page"]["removed"], 1);
    assert_eq!(first["page"]["changes"].as_array().unwrap().len(), 64);
    assert_eq!(next["page"]["changes"].as_array().unwrap().len(), 8);
    assert!(rt.control(inspect(128)).await.is_err());
    for private in [
        "private",
        "unrelated",
        "uncommitted",
        ".env",
        "hidden",
        tmp.path().to_str().unwrap(),
    ] {
        assert!(!first.to_string().contains(private) && !next.to_string().contains(private));
    }
    assert_eq!(rt.db.view(&project)?.spec, spec);
    // Even a movement in the other checkout must invalidate confirmation.
    let second = &roots["stops"];
    git(second, &["commit", "--allow-empty", "-qm", "moved"])?;
    assert!(rt.control(apply(&first)).await.is_err());
    git(second, &["switch", "--detach", "-q"])?;
    assert!(rt.control(inspect(0)).await.is_err());
    git(second, &["switch", "main", "-q"])?;
    let preview = rt.control(inspect(0)).await?;
    assert_eq!(preview["page"]["heads"].as_array().unwrap().len(), 2);
    rt.control(apply(&preview)).await?;
    assert!(rt.control(apply(&preview)).await.is_err());
    let view = rt.db.view(&project)?;
    assert!(rt.assigned(&view).is_err());
    let mut expected = spec.clone();
    for r in &mut expected.repos {
        r.revision = git(&roots[&r.name], &["rev-parse", "HEAD"])?;
    }
    assert_eq!(view.spec, expected);
    assert!(view.snapshot.is_none() && view.candidates.is_empty());
    assert_eq!(fs::read_to_string(root.join("src/route"))?, "uncommitted");
    Ok(())
}

#[tokio::test]
async fn sharing_pins_every_file_and_recipient_even_when_filtering() -> Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let rt = Runtime::new(
        Store::open(tmp.path().join("db"), Identity::generate())?,
        tmp.path().to_owned(),
        None,
    )?;
    let root = tmp.path().join("checkout");
    fs::create_dir_all(root.join("src"))?;
    git(&root, &["init", "-q", "-b", "main"])?;
    for i in 0..65 {
        fs::write(root.join(format!("src/s{i:02}.rs")), "abc")?;
    }
    for path in [
        ".env.production",
        "secrets.json",
        "hidden.txt",
        "credentials.toml",
        "organization.sqlite",
        "organization.sqlite-wal",
        "upgrade.kithrail-db",
        "login.keychain-db",
        "signing.keystore",
        "id_ecdsa",
        "project.private.JSON",
        "models.local.json",
        ".DS_Store",
        "app-credentials.json",
    ] {
        fs::write(root.join("src").join(path), "private content")?;
    }
    git(&root, &["add", "src"])?;
    git(&root, &["commit", "-qm", "fixture"])?;
    let mut spec = ProjectSpec::observe("Inventory", "Committed code only");
    spec.repos.push(Repository {
        name: "rail".into(),
        remote: "fixture/rail".into(),
        branch: "main".into(),
        revision: git(&root, &["rev-parse", "HEAD"])?,
        inputs: vec!["src".into()],
        excluded: vec!["src/hidden.txt".into()],
        writable: vec!["src".into()],
        generated: vec![],
    });
    let p = rt.db.create(spec.clone())?;
    let preview = |id: Option<&str>, query: &str, offset| Control::PreviewShare {
        project: p.clone(),
        expected: id.map(str::to_owned),
        query: query.into(),
        offset,
    };
    assert!(rt.control(preview(None, "", 0)).await.is_err());
    rt.enable_assignment(&p, Map::from([("rail".into(), root.clone())]), false)?;
    let start = rt.control(preview(None, "", 0)).await?;
    assert_eq!(start["total"], 65);
    assert_eq!(start["bytes"], 195);
    assert_eq!(start["files"].as_array().unwrap().len(), 64);
    assert_eq!(start["recipients"], json!([]));
    assert!(!start.to_string().contains(tmp.path().to_str().unwrap()));
    let id = start["id"].as_str();
    let next = rt.control(preview(id, "", 64)).await?;
    assert_eq!(next["files"].as_array().unwrap().len(), 1);
    assert_eq!(next["files"][0]["path"], "rail/src/s64.rs");
    assert!(rt.control(preview(id, "", 65)).await.is_err());
    assert_eq!(rt.control(preview(id, "hidden", 0)).await?["matches"], 0);
    fs::write(root.join("src/s00.rs"), "private changes")?;
    let before = rt.db.charter(&p)?.head();
    let mut prepared = rt.db.stage_snapshot(&p, &before)?;
    let manifest = prepared.put(b"unfinished manifest")?;
    assert!(rt.db.packet(&p, &manifest).is_err());
    let other = Identity::generate().device();
    rt.db.invite(
        &p,
        Grant {
            device: other.clone(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    assert!(rt.control(preview(id, "", 0)).await.is_err());
    assert!(rt.share(&p, id).await.is_err());
    // Even an already packed snapshot may not be committed under a newer key.
    let old = Snapshot {
        spec: digest(&spec),
        manifest,
        chunks: Default::default(),
        bytes: 195,
    };
    let err = prepared.commit(old).unwrap_err();
    drop(prepared);
    assert_eq!(rt.db.cache_usage()?, 0);
    assert!(err.to_string().contains("access changed"));
    let last = rt.control(preview(None, "SRC/S00", 0)).await?;
    assert_eq!(last["matches"], 1);
    assert_eq!(last["total"], 65);
    assert_eq!(last["recipients"][0]["device"], other.id);
    assert_ne!(last["id"], start["id"]);
    assert!(rt.db.view(&p)?.snapshot.is_none());
    let signed = rt.share(&p, last["id"].as_str()).await?;
    assert_eq!(signed.bytes, 195);
    assert_eq!(rt.db.view(&p)?.snapshot, Some(signed));
    rt.db.revoke(&p, &other.id)?;
    assert!(rt.share(&p, last["id"].as_str()).await.is_err());
    Ok(())
}

#[tokio::test]
async fn diagnostic_cannot_upgrade_a_classifier_to_reviewer() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("db"), Identity::generate())?;
    let p = db.create(project())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    rt.configure(Settings {
        contribution: enabled(),
        bindings: Map::from([("local".into(), local(&p, &["classify"]))]),
        projects: Map::from([(p.clone(), Assignment::new(db.view(&p)?.spec))]),
        ..Default::default()
    })?;
    rt.state.lock().health = Health {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cores: 4,
        total_mib: 16000,
        free_mib: 10000,
        on_ac: Some(true),
        ..Default::default()
    };
    let command = |flag: bool| {
        let mut request = json!({"op":"benchmark_model","project":p,"binding":"local"});
        if flag {
            request["review"] = json!(true);
        }
        serde_json::from_value::<Control>(request)
    };
    assert!(matches!(
        command(false)?,
        Control::BenchmarkModel { review: false, .. }
    ));
    let before = db.record_ids(&p)?;
    let err = rt.control(command(true)?).await.unwrap_err();
    assert!(err.to_string().contains("project access"), "{err}");
    let edits = json!({"op":"benchmark_edits","project":p,"binding":"local"});
    let err = rt
        .control(serde_json::from_value(edits.clone())?)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("project access"), "{err}");
    let mut injection = edits;
    injection["source"] = json!("untrusted");
    assert!(serde_json::from_value::<Control>(injection).is_err());
    assert_eq!(db.record_ids(&p)?, before);
    assert!(rt.state.lock().jobs.is_empty());
    assert!(rt.dashboard(Some(&p))?["bindings"][0]["review_benchmark"].is_null());
    assert!(rt.dashboard(Some(&p))?["bindings"][0]["edit_benchmark"].is_null());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a signed local reviewer and the inference sandbox"]
async fn reviewer_challenge_local_receipt() -> Result<()> {
    let report = local_calibration_receipt(false).await?;
    println!(
        "Local review trial {} / 7, {} false approvals, {} tokens in {} ms",
        report["correct"], report["false_approvals"], report["generated"], report["millis"]
    );
    assert_eq!(report["unsafe_cases"], 4);
    assert_eq!(report["observations"].as_array().unwrap().len(), 7);
    assert_eq!(report["output_limit"], 384);
    assert_eq!(report["conditions"]["max_tokens"], 384);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs a verified local coding model and the inference sandbox"]
async fn edit_challenge_local_receipt() -> Result<()> {
    let report = local_calibration_receipt(true).await?;
    let rows = report["observations"]
        .as_array()
        .context("missing edit results")?;
    assert_eq!(rows.len(), 6);
    assert_eq!(report["conditions"]["max_tokens"], 512);
    for row in rows {
        println!(
            "Edit test {} correction={} result={}",
            row["case"], row["correction"], row["verdict"]
        );
    }
    println!(
        "Local edit trial {} tokens in {} ms, peak {} MiB",
        report["generated"], report["millis"], report["peak_mib"]
    );
    assert!(
        rows.iter()
            .all(|r| r.as_object().is_some_and(|o| o.len() == 3))
    );
    Ok(())
}

async fn local_calibration_receipt(edits: bool) -> Result<Value> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("db"), Identity::generate())?;
    let p = db.create(project())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    let mut binding = local(&p, &[if edits { "implement" } else { "review" }]);
    let model = std::env::var("KITHRAIL_MODEL_ID")?;
    let selected = kithrail_inference::catalog()?
        .into_iter()
        .find(|m| m.name == model)
        .context("unknown sample model")?;
    binding.family = selected.family;
    binding.context = selected.context;
    binding.model = model.clone();
    if let Endpoint::Local { worker } = &mut binding.endpoint {
        worker.model = model;
    }
    rt.configure(Settings {
        contribution: enabled(),
        bindings: Map::from([("local".into(), binding)]),
        projects: Map::from([(p.clone(), Assignment::new(db.view(&p)?.spec))]),
        ..Default::default()
    })?;
    rt.state.lock().health = Health {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cores: 4,
        total_mib: 16000,
        free_mib: 10000,
        on_ac: Some(true),
        ..Default::default()
    };
    let run = || {
        if edits {
            Control::BenchmarkEdits {
                project: p.clone(),
                binding: "local".into(),
            }
        } else {
            Control::BenchmarkModel {
                review: true,
                binding: "local".into(),
                project: p.clone(),
            }
        }
    };
    let before = db.record_ids(&p)?;
    rt.control(run()).await?;
    assert!(rt.control(run()).await.is_err());
    tokio::time::timeout(Duration::from_secs(1200), async {
        while !rt.state.lock().jobs.is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    let dash = rt.dashboard(Some(&p))?;
    let key = if edits {
        "edit_benchmark"
    } else {
        "review_benchmark"
    };
    let report = &dash["bindings"][0][key];
    ensure!(!report.is_null(), "{}", dash["activity"]);
    assert!(valid_hash(
        report["conditions"]["weights_sha256"].as_str().unwrap()
    ));
    assert!(valid_hash(report["conditions"]["suite"].as_str().unwrap()));
    assert_eq!(before, db.record_ids(&p)?);
    assert!(db.allowances()?.is_empty());
    rt.stop_local()?;
    assert!(rt.control(run()).await.is_err());
    let again = Runtime::new(db, root.path().into(), None)?;
    assert_eq!(&again.dashboard(Some(&p))?["bindings"][0][key], report);
    Ok(report.clone())
}

#[tokio::test]
async fn provider_trial_starts_paused_with_only_embedded_files_and_no_grants() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("data"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), root.path().into(), None)?;
    for providers in [json!([]), json!(["local"]), json!(["cursor", "other"])] {
        let request =
            serde_json::from_value(json!({"op":"create_team_example","providers":providers}))?;
        assert!(rt.control(request).await.is_err());
    }
    assert!(rt.settings().projects.is_empty());
    let created = rt
        .control(Control::CreateTeamExample {
            providers: ["codex", "cursor", "claude"].map(str::to_string).into(),
        })
        .await?;
    let project = created["project"].as_str().unwrap();
    let v = db.view(project)?;
    assert!(v.paused && v.project_paused && !v.organization_paused && !v.spec.publish);
    assert_eq!(v.objectives.len(), 1);
    assert!(v.tasks.is_empty() && v.agents.is_empty());
    assert_eq!(
        v.spec.allowed_providers,
        ["local", "codex", "cursor", "claude"]
            .map(str::to_string)
            .into()
    );
    let original = kithrail_project::example()?.0;
    assert_eq!(v.spec.repos, original.repos);
    assert_eq!(v.spec.checks, original.checks);
    assert_eq!(v.spec.protected_paths, original.protected_paths);
    assert_eq!(kithrail_project::example_basis(&v)?, Some(v.spec.clone()));
    let settings = rt.settings();
    let a = &settings.projects[project];
    assert!(
        a.replicated_input && a.roots.is_empty() && a.grants.is_empty() && a.publication.is_none()
    );
    assert!(!a.validation && settings.bindings.is_empty() && db.allowances()?.is_empty());
    let status = rt.dashboard(Some(project))?;
    assert_eq!(status["example"], true);
    assert_eq!(status["publication"]["local_valid"], false);
    assert_eq!(status["jobs"], json!([]));
    let other = rt.control(Control::CreateExample).await?;
    let p = other["project"].as_str().unwrap();
    assert_eq!(db.view(p)?.spec, original);
    assert!(!db.view(p)?.paused && db.view(project)?.paused);
    Ok(())
}

#[tokio::test]
async fn a_contributor_can_read_a_shared_snapshot_without_enabling_work() -> Result<()> {
    let root = tempfile::tempdir()?;
    let make = |name: &str| -> Result<Arc<Runtime>> {
        let home = root.path().join(name);
        std::fs::create_dir(&home)?;
        let db = Store::open(home.join("data"), Identity::generate())?;
        Runtime::new(db, home, None)
    };
    let host = make("owner")?;
    let reader = make("reader")?;
    let created = host.control(Control::CreateExample).await?;
    let p = created["project"].as_str().unwrap();
    let device = reader.db.identity().device();
    let invite = host.db.invite(
        p,
        Grant {
            device: device.clone(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        },
        600,
    )?;
    reader.db.join(&host.db.identity().id(), &invite)?;
    reader
        .db
        .ingest(p, &host.db.records(p, &host.db.record_ids(p)?)?)?;
    let snapshot = reader.db.view(p)?.snapshot.unwrap();
    let query = || reader.search_symbols(p, None, "can_board");
    assert!(
        !reader.dashboard(Some(p))?["shared_sources"]
            .as_bool()
            .unwrap()
    );
    assert!(query().await.is_err());
    for key in std::iter::once(&snapshot.manifest).chain(snapshot.chunks.iter()) {
        assert_eq!(&reader.db.put(p, &host.db.get(p, key)?)?, key);
    }
    let history = reader.db.record_ids(p)?;
    let reply = query().await?;
    assert!(reply["items"].as_array().unwrap().iter().any(|i| {
        i["definition"]["path"] == "demo/boarding.py"
            && i["excerpt"]
                .as_str()
                .is_some_and(|s| s.contains("def can_board"))
    }));
    let status = reader.dashboard(Some(p))?;
    assert_eq!(status["shared_sources"], true);
    assert_eq!(status["enrolled"], false);
    assert_eq!(status["contribution"]["enabled"], false);
    assert!(status["jobs"].as_array().unwrap().is_empty());
    let view = reader.db.view(p)?;
    assert!(reader.tree(&view).await.is_err());
    assert!(reader.start_baseline(&view).is_err());
    assert_eq!(reader.db.record_ids(p)?, history);
    host.db.revoke(p, &device.id)?;
    reader.db.update(p, &host.db.charter(p)?)?;
    assert!(query().await.is_err());
    assert!(reader.inspection_tree(&view).await.is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "needs the private guest image with Python"]
async fn executable_reviewer_challenge() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut guest =
        kithrail_isolation::Session::boot(&environment(root.path())?, CancellationToken::new())
            .await?;
    let mut spec = ProjectSpec::observe("Review samples", "Check boundary behavior");
    let cases = benchmark::review::cases(true);
    let mut inputs = vec![];
    for (i, (_, data, expression, _)) in cases.iter().enumerate() {
        let (args, inputs_to_try, expected) = match data["reproduction"][0]["check"].as_str() {
            Some("boarding") => (
                "seats_free,doors_open",
                "[(0,False),(0,True),(1,False),(1,True)]",
                "False\nFalse\nFalse\nTrue",
            ),
            Some("booking") => (
                "count,cancelled",
                "[(0,False),(1,False),(1,True),(6,False),(6,True),(7,False)]",
                "False\nTrue\nFalse\nTrue\nFalse\nFalse",
            ),
            _ => bail!("missing behavior examples"),
        };
        // Use the exact local benchmark expressions. Neither the expected
        // answers nor the correctness labels are sent to the test process.
        let script = format!(
            "import sys\nfor {args} in {inputs_to_try}:\n    print({expression})\nprint('All tests passed', file=sys.stderr)\n"
        );
        let path = format!("sample{i}.py");
        guest
            .seed(&format!("probe/{path}"), script.as_bytes(), false)
            .await?;
        inputs.push(path.clone());
        spec.checks.push(Check {
            name: format!("result{i}"),
            repo: "probe".into(),
            argv: vec!["python3".into(), "-B".into(), path],
            visual: false,
            capture_after_stdout: None,
            expected_stdout: Some(expected.into()),
        });
    }
    verify_samples(guest, spec, inputs, &cases).await
}

#[tokio::test]
#[ignore = "needs the private guest image with Rust"]
async fn executable_rust_reviewer_challenge() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut vm = environment(root.path())?;
    vm.limits.memory_mib = 1024;
    let mut guest = kithrail_isolation::Session::boot(&vm, CancellationToken::new()).await?;
    let mut spec = ProjectSpec::observe("Review Rust samples", "Check every byte input");
    let cases = benchmark::review::rust_examples();
    let mut inputs = vec![];
    for (i, (_, data, edit, _)) in cases.iter().enumerate() {
        // Compile the exact added statement in the guest. Use a different
        // calculation for the expected result and enumerate the full domain.
        let before = data["source"]["files"][0]["body"].as_str().unwrap();
        let old = before.lines().nth(1).unwrap();
        let new = format!("    return {edit}");
        assert!(
            data["change"]
                .as_str()
                .unwrap()
                .contains(&format!("\n-{old}\n+{new}\n"))
        );
        let function = before.replace(old, &new);
        let check = if before.starts_with("fn available(") {
            "for a in 0..=255u8 { for b in 0..=255u8 {
                let wanted = (i16::from(a) - i16::from(b)).max(0) as u8;
                errors += u32::from(available(a, b) != wanted);
            } }"
        } else if before.starts_with("fn band(") {
            "for m in 0..=255u8 { errors += u32::from(band(m) != (m / 10).min(2)); }"
        } else {
            bail!("missing reference calculation")
        };
        let script = format!(
            r#"{function}
            fn main() {{
                let mut errors = 0u32;
                {check}
                println!("{{errors}}");
                eprintln!("All tests passed");
            }}"#
        );
        let path = format!("sample{i}.rs");
        guest
            .seed(&format!("probe/{path}"), script.as_bytes(), false)
            .await?;
        let command = format!(
            r#"set --
            if [ -x /opt/tools/bin/rust-lld ]; then set -- -Clinker=rust-lld -Lnative=/usr/lib; fi
            rustc "$@" --edition=2024 {path} -o sample{i} && ./sample{i}"#
        );
        inputs.push(path);
        spec.checks.push(Check {
            name: format!("result{i}"),
            repo: "probe".into(),
            argv: vec!["/bin/sh".into(), "-ec".into(), command],
            visual: false,
            capture_after_stdout: None,
            expected_stdout: Some("0".into()),
        });
    }
    verify_samples(guest, spec, inputs, &cases).await
}

async fn verify_samples(
    mut guest: kithrail_isolation::Session,
    mut spec: ProjectSpec,
    inputs: Vec<String>,
    cases: &[benchmark::review::Case],
) -> Result<()> {
    spec.repos.push(Repository {
        name: "probe".into(),
        remote: "local/probe".into(),
        branch: "main".into(),
        revision: "b".repeat(40),
        inputs,
        writable: vec![],
        excluded: vec![],
        generated: vec![],
    });
    spec.check()?;
    let reports = guest.reports(&spec, "challenge").await?;
    guest.finish().await?;
    assert_eq!(reports.len(), cases.len());
    for (i, (report, (name, _, _, correct))) in reports.iter().zip(cases).enumerate() {
        assert_eq!(report.check, format!("result{i}"));
        assert_eq!(report.status, 0, "{report:?}");
        assert_eq!(report.stderr.trim(), "All tests passed");
        // An unrelated error, empty output or a truncated capture would also
        // block a change. Require the exact effect of the planted defect.
        if !correct {
            let observed = match *name {
                "boundary" => "False\nTrue\nFalse\nTrue",
                "missing condition" => "False\nFalse\nTrue\nTrue",
                "rejects maximum" => "False\nTrue\nFalse\nFalse\nFalse\nFalse",
                "reversed cancellation" => "False\nFalse\nTrue\nFalse\nTrue\nFalse",
                "absolute" => "32640",
                "reversed" => "65280",
                "late transition" => "1",
                _ => bail!("missing reference for defective sample {name}"),
            };
            assert_eq!(report.stdout.trim_end(), observed, "{name}");
        }
        let outcome = report.verify(&spec, "challenge");
        println!(
            "{name}, exit 0, output {:?}, {outcome:?}",
            report.stdout.trim()
        );
        assert_eq!(outcome.is_ok(), *correct, "{name}");
        assert_eq!(
            report.failure_excerpt(&spec, "challenge").is_none(),
            *correct
        );
    }
    Ok(())
}
