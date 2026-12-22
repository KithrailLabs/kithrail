//! Test transport for the complete scheduler → merge → signed receipt path.
//! This module exists only in the unit test binary. No service endpoint,
//! credentials, checkout of proposed code or configurable destination.
use super::*;
use kithrail_project::ChangeSet;
use kithrail_publisher::{Enrollment, Forge, Protection, Status};
use std::{collections::BTreeSet, fs, sync::atomic::AtomicUsize};
mod independent;
mod scheduler_repair;
pub(crate) use scheduler_repair::priority_examples;

pub(crate) struct Fixture {
    // Keeping the TempDir alive owns the only writable repository.
    dir: tempfile::TempDir,
    path: &'static str,
    origin: String,
    staged: AtomicUsize,
    merges: AtomicUsize,
    lose_reply: bool,
}

impl Fixture {
    fn new(source: &Path, origin: &str, path: &'static str, lose_reply: bool) -> Result<Self> {
        ensure!(
            matches!(
                path,
                "src/express.sh" | "boarding.py" | THREAD_TEST | scheduler_repair::FILE
            ),
            "fixture path"
        );
        let dir = tempfile::tempdir()?;
        git(
            dir.path(),
            &[
                "clone",
                "-q",
                "--bare",
                "--no-local",
                source.to_str().unwrap(),
                "result.git",
            ],
        )?;
        Ok(Self {
            dir,
            path,
            origin: origin.into(),
            staged: AtomicUsize::new(0),
            merges: AtomicUsize::new(0),
            lose_reply,
        })
    }

    fn command(&self, args: &[&str]) -> Result<String> {
        git(&self.dir.path().join("result.git"), args)
    }

    fn oid(&self, reference: &str) -> Result<Id> {
        self.command(&["rev-parse", "--verify", reference])
    }

    fn verify_result(&self, v: &View, c: &Candidate) -> Result<()> {
        self.verify_latest(v, c, 1)
    }

    fn verify_latest(&self, v: &View, c: &Candidate, expected: usize) -> Result<()> {
        ensure!(
            self.staged.load(Ordering::SeqCst) == expected
                && self.merges.load(Ordering::SeqCst) == expected,
            "stage or merge repeated"
        );
        ensure!(
            c.published
                && c.receipts.len() == 1
                && c.adopted.is_empty()
                && c.reviews.len() == 2
                && c.reviews.keys().all(|r| !c.authors.contains(r)),
            "missing independent acceptance"
        );
        let published = &c.receipts[0];
        ensure!(
            v.spec.repos[0].revision == published.merge
                && self.oid("main")? == published.merge
                && self.oid("main^1")? == published.base
                && self.oid("main^2")? == published.head
                && self.oid("main^{tree}")? == self.oid("main^2^{tree}")?,
            "receipt does not match the merge"
        );
        ensure!(
            self.command(&["diff", "--name-only", "main^1", "main"])? == self.path,
            "unreviewed files changed"
        );
        self.command(&["fsck", "--strict"])?;
        Ok(())
    }
}

#[async_trait]
impl Forge for Fixture {
    async fn verify_base(&self, repo: &Repository) -> Result<()> {
        ensure!(
            repo.name
                == if matches!(self.path, THREAD_TEST | scheduler_repair::FILE) {
                    "kithrail"
                } else {
                    "demo"
                }
                && repo.remote == self.origin
                && repo.branch == "main"
                && self.oid("main")? == repo.revision,
            "unexpected fixture identity or revision"
        );
        Ok(())
    }

    async fn stage(&self, repo: &Repository, c: &Candidate, edits: &ChangeSet) -> Result<Stage> {
        self.verify_base(repo).await?;
        ensure!(
            edits.changes.len() == 1 && c.reviews.len() == 2 && c.checks.iter().all(|r| r.passed),
            "a failed or unverified proposal reached the publisher"
        );
        let edit = &edits.changes[0];
        ensure!(
            edit.repo == repo.name && edit.path == self.path && !edit.executable,
            "unexpected fixture edit"
        );
        let bytes = edit.bytes()?.context("missing bytes")?;
        let raw = self.dir.path().join("content");
        fs::write(&raw, &bytes)?;
        let blob = self.command(&["hash-object", "-w", "--no-filters", raw.to_str().unwrap()])?;
        ensure!(
            blob == kithrail_project::blob_hash(&bytes),
            "published different bytes"
        );
        self.command(&["read-tree", &repo.revision])?;
        self.command(&[
            "update-index",
            "--add",
            "--cacheinfo",
            "100644",
            &blob,
            self.path,
        ])?;
        let tree = self.command(&["write-tree"])?;
        let head = self.command(&[
            "commit-tree",
            &tree,
            "-p",
            &repo.revision,
            "-m",
            "Verified candidate",
        ])?;
        let target = format!("refs/heads/kithrail/{}", c.id);
        self.command(&["update-ref", &target, &head, &"0".repeat(40)])?;
        let number = self.staged.fetch_add(1, Ordering::SeqCst) + 1;
        println!("staged reviewed head {head}");
        Ok(Stage {
            repo: repo.name.clone(),
            base: repo.revision.clone(),
            head,
            pr: number.try_into()?,
            merge: None,
        })
    }

    async fn verify_staged(&self, repo: &Repository, s: &Stage, edits: &ChangeSet) -> Result<()> {
        ensure!(
            edits.changes.len() == 1
                && self.command(&["diff", "--name-only", &repo.revision, &s.head])? == self.path
                && self.oid(&format!("{}:{}", s.head, self.path))?
                    == kithrail_project::blob_hash(&edits.changes[0].bytes()?.unwrap()),
            "result does not match the reviewed change"
        );
        Ok(())
    }

    async fn inspect(&self, repo: &Repository, c: &Candidate, s: &Stage) -> Result<Status> {
        ensure!(
            repo.remote == self.origin
                && repo.name == s.repo
                && s.base == repo.revision
                && self.oid(&format!("refs/heads/kithrail/{}", c.id))? == s.head
                && self.oid(&format!("{}^", s.head))? == s.base,
            "candidate branch moved"
        );
        let tip = self.oid("main")?;
        if tip == s.base {
            return Ok(Status::Ready);
        }
        ensure!(
            self.oid("main^1")? == s.base
                && self.oid("main^2")? == s.head
                && self.oid("main^{tree}")? == self.oid("main^2^{tree}")?,
            "base moved independently"
        );
        Ok(Status::Merged(tip))
    }

    async fn merge(&self, repo: &Repository, c: &Candidate, s: &Stage) -> Result<Id> {
        ensure!(
            matches!(self.inspect(repo, c, s).await?, Status::Ready),
            "candidate is not current"
        );
        let tree = self.oid(&format!("{}^{{tree}}", s.head))?;
        let merge = self.command(&[
            "commit-tree",
            &tree,
            "-p",
            &s.base,
            "-p",
            &s.head,
            "-m",
            "Fixture merge",
        ])?;
        self.command(&["update-ref", "refs/heads/main", &merge, &s.base])?;
        let first = self.merges.fetch_add(1, Ordering::SeqCst) == 0;
        println!("merged reviewed head once at {merge}");
        if first && self.lose_reply {
            bail!("fixture lost the merge response")
        }
        Ok(merge)
    }
}

pub(super) fn enroll(
    rt: &Runtime,
    project: &str,
    source: &Path,
    path: &'static str,
    lose_reply: bool,
) -> Result<()> {
    let v = rt.db.view(project)?;
    let r = &v.spec.repos[0];
    let repo = Fixture::new(source, &r.remote, path, lose_reply)?;
    ensure!(rt.test_publisher.set(repo).is_ok(), "already enrolled");
    let enrollment = Enrollment {
        app_id: 1,
        installation_id: 1,
        project: project.into(),
        node: rt.db.identity().id(),
        expires: now()
            + if path == scheduler_repair::FILE {
                10_800
            } else {
                3600
            },
        repositories: Map::from([(
            r.name.clone(),
            Protection {
                repository_id: 1,
                visibility: kithrail_publisher::Visibility::Private,
                remote: r.remote.clone(),
                branch: r.branch.clone(),
                checks: Map::from([("private-vm".into(), 1)]),
            },
        )]),
    };
    let mut settings = rt.settings();
    let a = settings
        .projects
        .get_mut(project)
        .context("missing project")?;
    a.publication = Some(enrollment);
    a.publication_epoch = Some(v.epoch);
    rt.apply_settings(settings, None)
}

pub(super) async fn check_peers(peers: &[Arc<Runtime>], v: &View, c: &Candidate) -> Result<()> {
    let owner = &peers[0];
    let forge = owner.test_publisher.get().unwrap();
    forge.verify_result(v, c)?;
    ensure!(
        owner
            .state
            .lock()
            .feed
            .iter()
            .any(|m| m.error && m.message.contains("lost the merge response")),
        "expected the temporary transport failure"
    );
    ensure!(
        v.candidates.len() == 2
            && v.candidates.values().any(|other| other.id != c.id
                && other.checks.iter().any(|proof| !proof.passed)
                && other.staged.is_empty()),
        "failed change not preserved"
    );
    ensure!(
        forge.command(&["show", "main:src/express.sh"])? == "echo downtown",
        "wrong correction"
    );
    for receiver in &peers[1..] {
        receiver
            .sync_one(&owner.peer.as_ref().unwrap().address(&v.project))
            .await?;
        let replica = receiver.db.view(&v.project)?;
        ensure!(
            replica.spec == v.spec
                && replica.candidates[&c.id].receipts == c.receipts
                && replica.origins == v.origins
                && replica.intake_count(false) == v.intake_count(false),
            "publisher receipt did not converge"
        );
        let replay = receiver.tree(&replica).await?;
        ensure!(
            replay.reader().read("demo/src/express.sh").await? == b"echo downtown\n",
            "snapshot replay diverged"
        );
    }
    println!("failed revision blocked, three peers verified the sole merge after a lost response");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses four signed CPU models, the native VM service and a temporary bare Git repository"]
async fn model_driven_publication() -> Result<()> {
    automatic_exercise(Scenario::Single).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "uses three loopback peers, four CPU models, native VMs and a disposable Git publisher"]
async fn model_driven_publication_on_three_devices_after_lost_reply() -> Result<()> {
    automatic_exercise(Scenario::Distributed).await
}

const THREAD_TEST: &str = "crates/providers/tests/thread_budget.rs";

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "pinned Kithrail checkout, three loopback peers, four CPU models, VMs and local Git"]
async fn model_driven_publication_from_an_issue_on_kithrail_itself() -> Result<()> {
    automatic_exercise(Scenario::AddTest).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "four loopback operators, four CPU models, pinned Kithrail source and private guests"]
async fn model_driven_issue_with_separate_validation_and_review() -> Result<()> {
    automatic_exercise(Scenario::Independent { exchange: false }).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "driven by the optional Network fixture with a private observation exchange"]
async fn model_driven_issue_during_optional_outage() -> Result<()> {
    automatic_exercise(Scenario::Independent { exchange: true }).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
#[ignore = "three local peers, pinned registry downloads, four CPU models and six-crate Rust guests"]
async fn model_driven_repair_of_kithrail_scheduler() -> Result<()> {
    automatic_exercise(Scenario::Repair).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Single,
    Distributed,
    AddTest,
    Independent { exchange: bool },
    Repair,
}

// Only fetch the specified local commit. No upstream remote, hooks, working
// edits, outside issue service, provider credentials or real publication.
fn self_fixture(repo: &Path, repair: bool) -> Result<ProjectSpec> {
    let src = std::path::PathBuf::from(std::env::var("KITHRAIL_SELF_CHECKOUT")?).canonicalize()?;
    let head = git(&src, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    ensure!(
        head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()),
        "expected a commit"
    );
    git(
        repo,
        &[
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.file.allow=always",
            "fetch",
            "--no-recurse-submodules",
            "--no-tags",
            "--depth=1",
            "-q",
            src.to_str().context("local source path")?,
            &head,
        ],
    )?;
    git(repo, &["checkout", "-q", "-B", "main", "FETCH_HEAD"])?;
    ensure!(
        git(repo, &["rev-parse", "HEAD"])? == head
            && git(repo, &["remote"])?.is_empty()
            && (repair || !repo.join(THREAD_TEST).exists()),
        "expected an independent checkout with the selected test scope"
    );
    println!("Checking Kithrail commit {head}");
    if repair {
        scheduler_repair::seed(repo)
    } else {
        kithrail_project::kithrail_template(true)
    }
}

/// This fixture has two fixed review grants. If either device records a
/// local evidence hold, or the reviewers split, waiting longer cannot
/// produce a quorum. Do not retry a hold or grant another model access.
#[derive(Default)]
struct ReviewProgress {
    last: Option<(Id, usize, usize)>,
    reported_at: u64,
}

impl ReviewProgress {
    fn observe(&mut self, peers: &[Arc<Runtime>], view: &View, seconds: u64) -> Result<()> {
        for c in view
            .candidates
            .values()
            .filter(|c| c.gate(view.epoch, &view.spec) == Gate::Review)
        {
            let approvals = c.reviews.values().filter(|r| r.approve).count();
            let current = (c.id.clone(), c.reviews.len(), approvals);
            let changed = self.last.as_ref() != Some(&current);
            if !changed && seconds.saturating_sub(self.reported_at) < 30 {
                continue;
            }
            self.reported_at = seconds;
            self.last = Some(current);
            let need = c.reviews_needed();
            let mut held = 0;
            for (index, peer) in peers.iter().enumerate() {
                let node = peer.db.identity().id();
                let local = crate::review_holds::ReviewHolds::read(&peer.db, &view.project)?;
                held += view
                    .agents
                    .iter()
                    .filter(|(id, a)| {
                        a.node == node
                            && !c.reviews.contains_key(*id)
                            && local.get(&c.id, id).is_some()
                    })
                    .count();
                let guard = peer.state.lock();
                for job in guard.jobs.values().filter(
                    |job| matches!(&job.op,Operation::Review{candidate} if candidate==&c.id),
                ) {
                    if let Some(progress) = guard.progress.get(&job.key) {
                        println!(
                            "{seconds}s peer {index} reviewing, {} turns and {} response bytes",
                            progress.turns, progress.response_bytes
                        );
                    }
                }
            }
            println!(
                "{seconds}s review progress. {} votes, {approvals} approvals, {need} still needed, {held} held",
                c.reviews.len()
            );
            require_review_capacity(c.reviews.len(), need, held)?;
        }
        Ok(())
    }
}

fn require_review_capacity(votes: usize, remaining: usize, held: usize) -> Result<()> {
    ensure!(
        votes + remaining <= 2,
        "the decision needs an additional independent reviewer outside the two-person test roster"
    );
    ensure!(
        votes + remaining + held <= 2,
        "a reviewer exhausted its evidence prompts on this candidate"
    );
    Ok(())
}

#[test]
fn closed_review_roster_distinguishes_missing_evidence_from_a_split() -> Result<()> {
    require_review_capacity(0, 2, 0)?;
    require_review_capacity(1, 1, 0)?;
    assert!(
        require_review_capacity(1, 1, 1)
            .unwrap_err()
            .to_string()
            .contains("evidence")
    );
    assert!(
        require_review_capacity(2, 1, 0)
            .unwrap_err()
            .to_string()
            .contains("additional")
    );
    Ok(())
}

async fn automatic_exercise(scenario: Scenario) -> Result<()> {
    let distributed = scenario != Scenario::Single;
    let grouped = matches!(scenario, Scenario::Independent { .. });
    let own_source = grouped || matches!(scenario, Scenario::AddTest | Scenario::Repair);
    let repair = scenario == Scenario::Repair;
    // On ordinary teams the validator can be the first reviewer. Use a
    // dedicated device without model access for the public review policy.
    let first_reviewer = if grouped { 2 } else { 1 };
    let base = PathBuf::from(std::env::var("KITHRAIL_PUBLICATION_WEIGHTS")?);
    let tmp = tempfile::tempdir()?;
    let repo = tmp.path().join("original");
    fs::create_dir(&repo)?;
    git(&repo, &["init", "-q", "-b", "main"])?;
    let mut spec = if own_source {
        self_fixture(&repo, repair)?
    } else {
        for (name, bytes) in [
            (
                "boarding.py",
                include_bytes!("../../../../examples/boarding/boarding.py").as_slice(),
            ),
            (
                "check_boarding.py",
                include_bytes!("../../../../examples/boarding/check_boarding.py").as_slice(),
            ),
        ] {
            fs::write(repo.join(name), bytes)?;
        }
        git(&repo, &["add", "boarding.py", "check_boarding.py"])?;
        git(&repo, &["commit", "-qm", "Boarding exercise"])?;
        kithrail_project::example()?.0
    };
    let original = git(&repo, &["rev-parse", "HEAD"])?;
    let project_source = spec.repos[0].name.clone();
    let path = match scenario {
        Scenario::AddTest | Scenario::Independent { .. } => THREAD_TEST,
        Scenario::Repair => scheduler_repair::FILE,
        _ => "boarding.py",
    };
    spec.repos[0].revision = original.clone();
    spec.repos[0].remote = format!("fixture/{project_source}");
    spec.publish = true;
    let mut peers = Vec::new();
    for i in 0..(if distributed { first_reviewer + 2 } else { 1 }) {
        let dir = tmp.path().join(format!("device-{i}"));
        fs::create_dir(&dir)?;
        let db = Store::open(dir.join("db"), Identity::generate())?;
        let peer = if distributed {
            Some(Peer::loopback(db.clone(), 0).await?)
        } else {
            None
        };
        peers.push(Runtime::new(db, dir, peer)?);
    }
    let rt = &peers[0];
    let project = rt.db.create(spec.clone())?;
    if !grouped {
        rt.db.change_policy(&project, |p| p.allow_publish = true)?;
    }
    for receiver in &peers[1..] {
        let ticket = rt.db.invite(
            &project,
            Grant {
                device: receiver.db.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            3600,
        )?;
        receiver.db.join(&rt.db.identity().id(), &ticket)?;
    }
    if grouped {
        independent::configure(&peers, &project)?;
    }
    let catalog = kithrail_inference::catalog()?;
    // Compare two verified rosters without giving an author a review seat.
    let (author, independent) = if repair {
        scheduler_repair::roster()?
    } else {
        ("qwen2.5-coder-1.5b-q4", "qwen3-4b-q4")
    };
    for (i, node) in peers.iter().enumerate() {
        if i > 0 {
            node.sync_one(&rt.peer.as_ref().unwrap().address(&project))
                .await?;
        }
        for other in &peers {
            if !Arc::ptr_eq(node, other) {
                node.peer
                    .as_ref()
                    .unwrap()
                    .pair(&other.peer.as_ref().unwrap().address(&project))?;
            }
        }
        let mut assignment = Assignment::new(spec.clone());
        assignment.validation = !distributed || i == 1;
        if i == 0 {
            assignment
                .roots
                .insert(project_source.clone(), repo.clone());
        } else {
            assignment.replicated_input = true;
        }
        let mut environment = environment(&node.home)?;
        if own_source {
            // The real application allows a 600 s guest. The deliberately
            // small 180 s fixture cannot take a plan estimated at 300 s.
            environment.limits = Limits::default();
        }
        if repair {
            scheduler_repair::configure(&mut environment, &spec)?;
        }
        let mut settings = Settings {
            vm: Some(environment),
            contribution: Contribution {
                enabled: true,
                idle_seconds: if own_source {
                    Contribution::default().idle_seconds
                } else {
                    0
                },
                slots: 1,
                ..Default::default()
            },
            projects: Map::from([(project.clone(), assignment)]),
            ..Default::default()
        };
        for (name, role, device) in [
            ("qwen3-0.6b-q8", "classify", 0),
            (author, "implement", 0),
            ("qwen3-1.7b-q8", "review", first_reviewer),
            (independent, "review", first_reviewer + 1),
        ] {
            if distributed && i != device {
                continue;
            }
            let model = catalog
                .iter()
                .find(|m| m.name == name)
                .context("missing model")?;
            let mut binding = local(&project, &[role]);
            binding.id = name.into();
            binding.model = name.into();
            binding.family = model.family.clone();
            binding.context = model.context;
            let Endpoint::Local { worker } = &mut binding.endpoint else {
                unreachable!()
            };
            worker.model = name.into();
            worker.weights = base.join(&model.file);
            worker.gpu = false;
            model.verify(&worker.weights).await?;
            settings.bindings.insert(binding.id.clone(), binding);
        }
        node.configure(settings)?;
        if repair {
            scheduler_repair::prepare(node, &project, i).await?;
        }
        if i == 0 {
            if !grouped {
                enroll(rt, &project, &repo, path, distributed)?;
            }
            if distributed {
                let preview = rt.preview_share(&project, None, "", 0).await?;
                ensure!(
                    preview["recipients"]
                        .as_array()
                        .is_some_and(|r| r.len() == peers.len() - 1),
                    "unexpected recipients"
                );
                rt.share(&project, preview["id"].as_str()).await?;
            }
        }
    }
    let start = std::time::Instant::now();
    if own_source {
        crate::intake::tests::submit_fixture(
            rt,
            &project,
            if repair {
                scheduler_repair::REQUEST
            } else {
                include_str!("../../../../examples/kithrail-regression.txt").trim()
            },
            !grouped,
        )
        .await?;
    }
    let observation = if let Scenario::Independent { exchange } = scenario {
        Some(independent::Observation::begin(rt, &project, exchange).await?)
    } else {
        None
    };
    let mut services = vec![tokio::spawn(rt.clone().run())];
    let deadline = match scenario {
        Scenario::Single => 1800,
        Scenario::Repair => 7200,
        _ => 3000,
    };
    let outcome=tokio::time::timeout(Duration::from_secs(deadline),async{
        if !own_source { rt.control(Control::Objective {
            project: project.clone(),
            title: kithrail_project::SAMPLE_TITLE.trim().to_owned(),
            priority: Priority::Directed,
            from_baseline: None,
            goal: Some(GoalInput {
                expected: digest(&rt.db.view(&project)?.spec),
                persistent: true,
                target: None,
            }),
        }).await?; }
        let mut last=String::new();
        let mut shown=false;
        let mut proposed=None;
        let mut diagnosed=repair.then(|| scheduler_repair::Diagnostics::new(&repo)).transpose()?;
        let mut reviews=ReviewProgress::default();
        loop {
            let status=rt.control(Control::Status{project:Some(project.clone()),focus:None}).await?;
            let jobs=status["jobs"].as_array().unwrap().iter().map(|j|j["label"].as_str().unwrap_or("unknown")).collect::<Vec<_>>();
            let remote=status["peer_work"].as_array().into_iter().flatten().filter_map(|w|w["label"].as_str()).collect::<Vec<_>>();
            let line=format!("{} agents {jobs:?} peers {remote:?} {} {} {} {}",status["view"]["agents"].as_object().unwrap().len(),status["states"],status["gates"],status["blocked"],status["waiting"]);
            if line!=last {println!("{}s {line}",start.elapsed().as_secs());last=line;}
            let v=rt.db.view(&project)?;
            reviews.observe(&peers,&v,start.elapsed().as_secs())?;
            if let Some(diagnostics) = &mut diagnosed {
                scheduler_repair::report_failures(rt,&v,diagnostics);
            }
            ensure!(!v.tasks.values().any(|task| task.question.is_some()),
                "the unattended exercise stopped for guidance");
            if own_source && !shown && let Some(t)=v.tasks.values().next(){
                println!("Issue plan requires {} s, {} MiB and {} tokens. Guest limit {} s",t.work.needs.seconds,t.work.needs.ram_mib,t.work.needs.tokens,rt.settings().vm.unwrap().limits.seconds);
                shown=true;
            }
            // Stagger when each reviewer contributes compute. On one machine
            // the isolated nodes cannot see each other's memory reservations.
            // Only availability changes. Each node chooses all of its own work.
            if distributed && ((services.len()==1 && !v.candidates.is_empty())||
                (grouped && services.len()==2 && v.candidates.values().any(|c| c.gate(v.epoch,&v.spec)==Gate::Review))||
                (services.len()==first_reviewer+1 && v.candidates.values().any(|c|!c.reviews.is_empty()))) {
                let index=services.len();
                println!("{}s peer {index} became available",start.elapsed().as_secs());
                services.push(tokio::spawn(peers[index].clone().run()));
            }
            // Leave the fixture unenrolled until all four operators have
            // observed the proposal. A passing proposal is not a Git receipt.
            if let Some(observation) = &observation && proposed.is_none()
                && let Some(c) = v.candidates.values().find(|c| c.gate(v.epoch, &v.spec)==Gate::Approved)
                && observation.proposal(&peers, &v, c)?
            {
                proposed = Some(c.id.clone());
                enroll(rt, &project, &repo, path, true)?;
            }
            if let Some(c)=v.candidates.values().find(|c|c.published){
                let forge=rt.test_publisher.get().unwrap();
                forge.verify_result(&v,c)?;
                ensure!(v.state(&v.tasks[&c.task],now())==State::Completed &&
                    v.agents.len()==4 && v.tasks.values().filter(|t|t.objective==v.tasks[&c.task].objective).count()==1,
                    "unexpected workforce or task state");
                if own_source {
                    ensure!(matches!(v.origins.get(&v.tasks[&c.task].objective),Some(Origin::Github{issue}) if issue.number==1)
                        && v.intake_count(true)==0 && v.intake_count(false)<=1, "unexpected source or repeated follow-up");
                } else {ensure!(v.tasks.len()==1,"unexpected extra task");}
                let mut proofs=BTreeSet::new();
                for checks in std::iter::once(&c.checks).chain(c.reviews.values().map(|r|&r.reruns)) {
                    let result=checks.iter().find(|s|s.check==v.spec.checks[0].name && s.passed).context("missing independent test result")?;
                    if own_source {
                        let evidence=rt.control(Control::Evidence{project:project.clone(),object:result.proof.clone(),inspect:true}).await?;
                        let stdout=evidence["report"]["stdout"].as_str().context("missing guest output")?;
                        if repair {
                            scheduler_repair::verify_run(stdout)?;
                        } else {
                            let expected=["Detected rounding down","Detected resuming too early","Detected resuming too late","Detected delayed activation"];
                            ensure!(stdout.lines().eq(expected), "incomplete detection across the four mutations");
                        }
                    }
                    ensure!(proofs.insert(&result.proof) && !rt.db.get(&project,&result.proof)?.is_empty(),"repeated or missing proof");
                }
                let decisions: Vec<_> = v.knowledge.iter().filter(|(_,n)| n.links.contains(&c.id)).collect();
                ensure!(decisions.len() == 1 && v.decision_limit(decisions[0].1).is_none()
                    && proofs.iter().all(|proof| decisions[0].1.evidence.contains(*proof))
                    && decisions[0].1.evidence.contains(&c.artifact), "missing integration decision or proof");
                let tree=rt.tree(&v).await?;
                let bytes=tree.reader().read(&format!("{project_source}/{path}")).await?;
                ensure!(forge.oid(&format!("main:{}",forge.path))?==kithrail_project::blob_hash(&bytes),
                    "the signed post-publication snapshot differs from Git");
                if repair {
                    scheduler_repair::verify_tree(&repo,forge,rt,&v,c)?;
                }
                ensure!(git(&repo,&["rev-parse","HEAD"])?==original && git(&repo,&["status","--porcelain"])?.is_empty(),
                    "the input checkout changed");
                ensure!(status["accounts"].as_object().is_some_and(|a|a.is_empty()),"unexpected account");
                if distributed { verify_consensus(&peers,&v,c,&proofs,first_reviewer).await?; }
                if let Some(observation) = &observation {
                    ensure!(proposed.as_ref() == Some(&c.id), "a different proposal was published");
                    observation.record(&peers,&v,c,Delivery::Integrated)?;
                }
                println!("Published {} once with {} fresh checks and {} reviewers. Git and the replayed snapshot match.",
                    c.receipts[0].merge,proofs.len(),c.reviews.len());
                break;
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        Ok::<_,anyhow::Error>(())
    }).await;
    for node in &peers {
        node.stop.cancel();
    }
    for service in services {
        service.await??;
    }
    if !matches!(outcome, Ok(Ok(()))) {
        for node in &peers {
            eprintln!("{:?}", node.state.lock().feed);
        }
    }
    outcome??;
    Ok(())
}

async fn verify_consensus(
    peers: &[Arc<Runtime>],
    v: &View,
    c: &Candidate,
    proofs: &BTreeSet<&Id>,
    first_reviewer: usize,
) -> Result<()> {
    let publisher = &peers[0];
    let reviewer_nodes: BTreeSet<_> = c
        .reviews
        .keys()
        .map(|id| v.agents[id].node.clone())
        .collect();
    ensure!(
        reviewer_nodes
            == peers[first_reviewer..]
                .iter()
                .map(|p| p.db.identity().id())
                .collect()
            && c.validator.as_ref() == Some(&peers[1].db.identity().id())
            && c.authors
                .iter()
                .all(|id| v.agents[id].node == publisher.db.identity().id()),
        "roles did not remain on independent devices"
    );
    ensure!(
        publisher
            .state
            .lock()
            .feed
            .iter()
            .any(|m| m.error && m.message.contains("lost the merge response")),
        "publisher did not observe the interrupted response"
    );
    let forge = publisher.test_publisher.get().unwrap();
    let expected = forge.oid(&format!("main:{}", forge.path))?;
    tokio::time::timeout(Duration::from_secs(120), async {
        for receiver in &peers[1..] {
            loop {
                let replica = receiver.db.view(&v.project)?;
                if replica.spec == v.spec
                    && v.origins
                        .iter()
                        .all(|(id, origin)| replica.origins.get(id) == Some(origin))
                    && digest(&replica.knowledge) == digest(&v.knowledge)
                    && replica.candidates.get(&c.id).is_some_and(|r| {
                        r.receipts == c.receipts
                            && digest(&r.reviews) == digest(&c.reviews)
                            && r.checks == c.checks
                            && r.published
                    })
                    && proofs.iter().all(|hash| {
                        receiver
                            .db
                            .get(&v.project, hash)
                            .is_ok_and(|b| !b.is_empty())
                    })
                    && workflow::Inputs::local(&receiver.db, &replica)?
                        .candidate(&replica, &replica.candidates[&c.id])
                {
                    ensure!(
                        replica.state(&replica.tasks[&c.task], now()) == State::Completed,
                        "peer did not complete the task"
                    );
                    let result=receiver.outcome(&v.project,Some(&v.tasks[&c.task].objective),None)?;
                    let report = &result["tasks"][0]["results"][0];
                    let basis = if first_reviewer == 2 { "operators" } else { "agents" };
                    ensure!(result["status"]=="integrated" && result["deployment"]=="unobserved"
                        && report["verified"]==true,
                        "the recovered result must distinguish integration from deployment: {result}");
                    ensure!(report["review_basis"] == basis && report["policy_epoch"] == c.epoch
                        && report["validator"] == json!(c.validator)
                        && report["receipts"] == json!(c.receipts)
                        && report["reviews"].as_array().is_some_and(|votes| {
                            votes.len() == 2 && c.reviews.values().all(|vote| votes.iter().any(|row|
                                row["reviewer"] == vote.reviewer && row["weight"] == vote.weight &&
                                row["approve"] == vote.approve && row["blocking"] == vote.blocking))
                        }), "recovered report differs from the review and merge records");
                    let tree = receiver.tree(&replica).await?;
                    let bytes = tree
                        .reader()
                        .read(&format!("{}/{}", v.spec.repos[0].name, forge.path))
                        .await?;
                    ensure!(
                        kithrail_project::blob_hash(&bytes) == expected,
                        "peer replay differs from Git"
                    );
                    ensure!(
                        receiver.db.allowances()?.is_empty(),
                        "unexpected remote allowance"
                    );
                    break;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("peers did not receive the receipt and evidence automatically")??;
    forge.verify_result(v, c)?;
    println!(
        "All {} peers agree on the validated Git revision, approvals, proof objects and unique merge after losing its response.",
        peers.len()
    );
    Ok(())
}

/// Exercise the next two jobs on the same enrollment. The reviewers only
/// possess the original snapshot and the published chain of changes.
pub(super) async fn finish_incoming_work(
    peers: &[Arc<Runtime>],
    v: &View,
    issue: &Candidate,
) -> Result<()> {
    let owner = &peers[0];
    let project = &v.project;
    let forge = owner.test_publisher.get().unwrap();
    let follow = v
        .origins
        .iter()
        .find_map(|(id, source)| match source {
            Origin::Review { candidate, .. } if candidate == &issue.id => Some(id.clone()),
            _ => None,
        })
        .context("expected a single review follow-up")?;
    let mut base = issue.receipts[0].merge.clone();
    for (expected, contents) in [(2, ANNOTATED), (3, FORMATTED)] {
        let request = if expected == 2 {
            follow.clone()
        } else {
            owner
                .control(Control::Objective {
                    project: project.clone(),
                    title: ROUTE_FORMAT.into(),
                    priority: Priority::Directed,
                    from_baseline: None,
                    goal: None,
                })
                .await?["objective"]
                .as_str()
                .context("missing direct objective")?
                .to_owned()
        };
        let current = loop {
            let current = owner.db.view(project)?;
            if current.publication_order.len() >= expected {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        let latest = &current.candidates[&current.publication_order[expected - 1]];
        forge.verify_latest(&current, latest, expected)?;
        ensure!(
            current.tasks[&latest.task].objective == request
                && latest.receipts[0].base == base
                && latest
                    .reviews
                    .values()
                    .all(|vote| vote.suggestion.is_none())
                && current.origins.len() == 2
                && current.pending_intake().is_empty()
                && current.next_suggestion().is_none(),
            "the published revision, request provenance or suggestion count diverged"
        );
        ensure!(
            forge.command(&["show", "main:src/express.sh"])? == contents.trim_end(),
            "the changes did not build on the preceding acceptance"
        );
        for peer in &peers[1..] {
            peer.sync_one(&owner.peer.as_ref().unwrap().address(project))
                .await?;
            let replica = peer.db.view(project)?;
            ensure!(
                replica.spec == current.spec
                    && replica.publication_order == current.publication_order
                    && replica.origins == current.origins
                    && replica.candidates[&latest.id].receipts == latest.receipts,
                "peer missed a publication"
            );
            let tree = peer.tree(&replica).await?;
            ensure!(
                tree.reader().read("demo/src/express.sh").await? == contents.as_bytes(),
                "snapshot and merged content differ"
            );
        }
        base.clone_from(&latest.receipts[0].merge);
    }
    println!("issue, one reviewer follow-up and a direct request landed in order on three peers");
    Ok(())
}
