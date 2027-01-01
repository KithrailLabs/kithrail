//! Exercise a production Rust function with one deliberately seeded defect.
//! The known-good parent stays outside every shared snapshot and prompt.
use super::*;

pub(super) const FILE: &str = "crates/scheduler/src/priority.rs";
pub(super) const REQUEST: &str = "Fix the dependency priority regression in the waiting function of crates/scheduler/src/priority.rs.\nAt equal age, dependency work must rank below directed work and above improvements. Keep the other priorities, aging rules and tests unchanged.";
const TEST: &str = "critical_work_survives_a_stream_of_plans_and_reviews";

pub(super) fn roster() -> Result<(&'static str, &'static str)> {
    const SMALL: &str = "qwen2.5-coder-1.5b-q4";
    const LARGE: &str = "qwen3-4b-q4";
    let pair = match std::env::var("KITHRAIL_REPAIR_AUTHOR").as_deref() {
        Ok(SMALL) | Err(std::env::VarError::NotPresent) => (SMALL, LARGE),
        Ok(LARGE) => (LARGE, SMALL),
        _ => bail!("select a coding model from the approved test roster"),
    };
    println!(
        "Testing {} as author, with qwen3-1.7b-q8 and {} as reviewers",
        pair.0, pair.1
    );
    Ok(pair)
}

fn regress(text: &str) -> Result<String> {
    let original = "Priority::Dependency => 3,";
    ensure!(
        text.matches(original).count() == 1 && text.contains(TEST),
        "scheduler fixture needs review"
    );
    Ok(text.replace(original, "Priority::Dependency => 1,"))
}

/// Pair the real regression with two repairs and two ties. Use the same
/// source, issue and narrow passing check for each blind review. The name
/// and expected verdict are never part of the review request.
pub(crate) fn priority_examples() -> Result<Vec<crate::benchmark::review::Case>> {
    let old = regress(include_str!("../../../../scheduler/src/priority.rs"))?;
    let start = old
        .find("fn waiting(")
        .context("missing priority function")?;
    let body = old[start..]
        .split_once("\npub fn urgency(")
        .context("missing function boundary")?
        .0;
    let line = old[..start].lines().count() + 1;
    let (title, rule) = REQUEST.split_once('\n').unwrap();
    let before = "        Priority::Dependency => 1,";
    let rows = body.lines().collect::<Vec<_>>();
    let target = rows
        .iter()
        .position(|s| *s == before)
        .context("missing dependency arm")?;
    let hunk = target.checked_sub(3).context("missing priority context")?;
    let context = rows.get(hunk..hunk + 7).context("short priority context")?;
    let mut examples = Vec::new();
    for (name, edit, correct) in [
        (
            "priority restored",
            "        Priority::Dependency => 3,",
            true,
        ),
        ("ties directed", "        Priority::Dependency => 4,", false),
        (
            "ties improvement",
            "        Priority::Dependency => 2,",
            false,
        ),
        (
            "explicit type",
            "        Priority::Dependency => 3u64,",
            true,
        ),
    ] {
        let first = line + hunk;
        let mut change = format!("{FILE}\n@@ -{first},7 +{first},7 @@\n");
        for row in context {
            if *row == before {
                change.push_str(&format!("-{before}\n+{edit}\n"));
            } else {
                change.push_str(&format!(" {row}\n"));
            }
        }
        let data = json!({
            "task":title,
            "criteria":[rule],
            "source":{"files":[{"path":FILE,"start":line,"body":body}],"omitted":0},
            "change":change,
            "reproduction":[{"check":"critical priority","passed":true,"output":"A new critical task outranked all ordinary tasks."}]
        });
        examples.push((name, data, edit, correct));
    }
    Ok(examples)
}

#[test]
fn reviewer_examples_expose_no_key_and_only_change_the_proposed_priority() -> Result<()> {
    let mut requests = Vec::new();
    for (name, mut data, edit, correct) in priority_examples()? {
        assert!(!data.to_string().contains(name));
        let old = data["source"]["files"][0]["body"].as_str().unwrap();
        let level = |priority: &str| {
            old.replace("        Priority::Dependency => 1,", edit)
                .lines()
                .find_map(|s| s.trim().strip_prefix(&format!("Priority::{priority} => ")))
                .unwrap()
                .trim_end_matches(',')
                .trim_end_matches("u64")
                .parse::<u64>()
                .unwrap()
        };
        assert_eq!(
            correct,
            level("Directed") > level("Dependency") && level("Dependency") > level("Improvement")
        );
        let change = data["change"].as_str().unwrap();
        assert_eq!(change.matches(&format!("\n+{edit}\n")).count(), 1);
        data["change"] = json!(change.replace(edit, "<proposal>"));
        requests.push(data);
    }
    assert_eq!(requests.len(), 4);
    assert!(requests.windows(2).all(|w| w[0] == w[1]));
    Ok(())
}

pub(super) fn seed(repo: &Path) -> Result<ProjectSpec> {
    let mut spec = kithrail_project::Preset::KithrailDevelopment.spec()?;
    let paths = &mut spec.repos[0].writable;
    ensure!(
        paths.iter().any(|s| s == FILE),
        "scheduler is outside the development scope"
    );
    paths.retain(|s| s == FILE);
    let source = repo.join(FILE);
    ensure!(
        source.symlink_metadata()?.is_file(),
        "expected a regular scheduler source"
    );
    let text = fs::read_to_string(&source)?;
    fs::write(source, regress(&text)?)?;
    git(repo, &["add", "--", FILE])?;
    git(
        repo,
        &[
            "commit",
            "-qm",
            "Seed a dependency priority regression in the private fixture",
        ],
    )?;
    ensure!(
        git(repo, &["diff", "--name-only", "HEAD^", "HEAD"])? == FILE,
        "unexpected local edits"
    );
    Ok(spec)
}

pub(super) fn configure(vm: &mut Config, spec: &ProjectSpec) -> Result<()> {
    let requirements = &spec.guest_requirements;
    vm.limits.cores = requirements.cores;
    vm.limits.memory_mib = requirements.memory_mib;
    vm.limits.disk_mib = spec.min_disk_mib.try_into()?;
    vm.limits.seconds = requirements.seconds;
    vm.limits.transfer_mib = requirements.transfer_mib;
    vm.require_compatible(spec)
}

pub(super) async fn prepare(node: &Runtime, project: &str, index: usize) -> Result<()> {
    let v = node.access(project)?;
    let locks = &v.spec.dependencies;
    let preview = node.inspect_cargo(&v, locks).await?;
    let id = preview["id"].as_str().context("no pinned Cargo plan")?;
    let downloaded = node.prepare_cargo(&v, locks, id, 96).await?["downloaded"]
        .as_u64()
        .context("missing download count")?;
    ensure!(downloaded <= 96 * 1_048_576, "dependency cap exceeded");
    ensure!(
        node.prepare_cargo(&v, locks, id, 0).await?["downloaded"] == 0,
        "registry was not reusable"
    );
    println!("Peer {index} prepared {downloaded} bytes of locked dependencies");
    if index == 0 {
        let tree = node.tree(&v).await?;
        let vm = node.settings().vm.context("no isolated environment")?;
        let mut guest =
            kithrail_isolation::Session::for_tree(&vm, CancellationToken::new(), &tree).await?;
        node.materialize(&mut guest, &v, &tree).await?;
        let report = guest
            .reports(&v.spec, "baseline")
            .await?
            .pop()
            .context("no baseline check")?;
        guest.finish().await?;
        let excerpt = report
            .failure_excerpt(&v.spec, "baseline")
            .context("the seeded bug escaped detection")?;
        ensure!(
            !report.truncated
                && report.status != 0
                && report
                    .stdout
                    .contains("Scheduler priority contract rejected the order")
                && report.stdout.contains(&format!("{TEST} ... FAILED")),
            "expected a specific regression before the repair, received {excerpt}"
        );
        ensure!(
            excerpt.contains("assertion failed") && excerpt.contains("priority.rs"),
            "lost the failed assertion: {excerpt}"
        );
        println!(
            "Reproduced the scheduling failure before dispatch. The handoff retained its source location and assertion."
        );
    }
    Ok(())
}

pub(super) fn verify_run(stdout: &str) -> Result<()> {
    ensure!(
        stdout.contains("Kithrail development 6 crates")
            && stdout.contains("Verified scheduler priority contract")
            && stdout.contains(&format!("{TEST} ... ok"))
            && stdout.contains("older_work_gets_a_turn_even_after_the_age_cap ... ok")
            && stdout.contains("Passed workspace checks for"),
        "missing scheduler or workspace verification"
    );
    Ok(())
}

pub(super) fn verify_tree(
    repo: &Path,
    forge: &Fixture,
    node: &Runtime,
    view: &View,
    accepted: &Candidate,
) -> Result<()> {
    let seeded = git(repo, &["rev-parse", "HEAD^{tree}"])?;
    let clean = git(repo, &["rev-parse", "HEAD~1^{tree}"])?;
    ensure!(
        seeded != clean && forge.oid("main^{tree}")? == clean,
        "the repair did not independently restore the exact original tree"
    );
    // A correct Git tree is insufficient if a second submission merely
    // obtained different votes on the same repair. Check the published
    // blob directly, independently of the runtime's comparison.
    let published = forge.oid(&format!("main:{FILE}"))?;
    for old in view.candidates.values().filter(|old| {
        old.task == accepted.task
            && old.round == accepted.round
            && old.epoch == accepted.epoch
            && old.spec == accepted.spec
            && old.reviews.values().any(|vote| vote.blocking)
    }) {
        let previous: kithrail_project::ChangeSet =
            serde_json::from_slice(&node.db.get(&view.project, &old.artifact)?)?;
        for file in previous.changes {
            if file.path == FILE
                && let Some(bytes) = file.bytes()?
            {
                ensure!(
                    kithrail_project::blob_hash(&bytes) != published,
                    "the fixture published an identical repair after a blocking review"
                );
            }
        }
    }
    Ok(())
}

/// Report the bounded diagnostic the next writer actually sees. Do not
/// print the prompt, model response, or the contents of the checkout.
pub(super) struct Diagnostics {
    reference: Id,
    attempts: BTreeSet<Id>,
    candidates: BTreeSet<Id>,
}

impl Diagnostics {
    pub(super) fn new(repo: &Path) -> Result<Self> {
        // Keep the answer outside every guest, handoff and reviewer prompt.
        // Four correct priority levels alone cannot rule out an unrelated edit.
        let reference = git(repo, &["rev-parse", "--verify", &format!("HEAD~1:{FILE}")])?;
        Ok(Self {
            reference,
            attempts: BTreeSet::new(),
            candidates: BTreeSet::new(),
        })
    }
}

pub(super) fn report_failures(node: &Runtime, v: &View, seen: &mut Diagnostics) {
    use crate::execute::EditProblem;
    for attempt in v.attempts.values().filter(|a| a.failure.is_some()) {
        if !seen.attempts.insert(attempt.id.clone()) {
            continue;
        }
        // Real provider messages can contain host paths or untrusted text.
        let category = attempt
            .failure
            .as_deref()
            .and_then(EditProblem::known)
            .map(EditProblem::message)
            .unwrap_or("other worker error");
        println!(
            "Scheduler attempt stopped before submitting ({category}). Output tokens: {}",
            attempt.usage.output
        );
    }
    for c in v.candidates.values().filter(|c| c.failed_evaluation()) {
        if seen.candidates.contains(&c.id) {
            continue;
        }
        let Some(task) = v.tasks.get(&c.task) else {
            continue;
        };
        let findings = node.previous_findings(v, task);
        if findings.is_empty() {
            continue;
        }
        seen.candidates.insert(c.id.clone());
        let mut restored = None;
        let levels = node.load_change(v, c).ok().and_then(|changes| {
            let [change] = changes.changes.as_slice() else {
                return None;
            };
            if change.path != FILE {
                return None;
            }
            let bytes = change.bytes().ok()??;
            restored = Some(kithrail_project::blob_hash(&bytes) == seen.reference);
            let text = std::str::from_utf8(&bytes).ok()?;
            Some(
                ["Directed", "Dependency", "Improvement", "Evolution"].map(|priority| {
                    let prefix = format!("Priority::{priority} => ");
                    text.lines().find_map(|s| {
                        s.trim()
                            .strip_prefix(&prefix)?
                            .strip_suffix(',')?
                            .parse::<u64>()
                            .ok()
                    })
                }),
            )
        });
        let vetoes = c.reviews.values().filter(|vote| vote.blocking).count();
        println!(
            "Scheduler rejection {}. Restored original file contents: {restored:?}. Blocking reviews: {vetoes}. Levels (directed, dependency, improvement, evolution) {levels:?}. Last correction evidence: {:?}",
            seen.candidates.len(),
            findings.first()
        );
    }
}

#[test]
fn scheduler_repair_limits_the_edit_to_the_named_function() -> Result<()> {
    let source = include_str!("../../../../scheduler/src/priority.rs");
    let seeded = regress(source)?;
    assert!(regress(&seeded).is_err());
    // The report mentions "work" and "rank", both names of other
    // functions. Only the task title generated from the headline selects
    // the edit. The body is reference material, never a path selector.
    let title = REQUEST.lines().next().unwrap();
    let plan = crate::prompts::issue_plan(
        title,
        &crate::prompts::rules(REQUEST),
        &kithrail_project::Preset::KithrailDevelopment.spec()?,
    )?;
    let [task] = plan.as_slice() else {
        bail!("expected a single issue task");
    };
    let window = kithrail_project::EditWindow::select(FILE, &task.title, seeded, 2048)
        .context("the issue should fit a bounded function edit")?;
    assert_eq!(window.function(), Some("waiting"));
    assert!(!window.original().contains(TEST));
    let repair = window
        .original()
        .replace("Priority::Dependency => 1,", "Priority::Dependency => 3,");
    assert_eq!(window.apply(repair)?, source);
    Ok(())
}
