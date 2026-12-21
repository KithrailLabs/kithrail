//! A small, fixed relevance set for comparing future retrieval strategies.
//! Each row has one intended answer and three independently phrased queries.
//! Keep the harder paraphrases in the denominator, even when FTS has no hit.
use anyhow::Result;
use kithrail_core::{Action, Channel, Id, Note, ProjectSpec};
use kithrail_identity::Identity;
use kithrail_store::Store;
use std::time::Instant;

const CASES: &[(&str, &str, &str, &str)] = &[
    (
        "Boarding rule",
        "Keep doors open and require at least one free seat before admitting a passenger.",
        "Should can_board check seats and doors?",
        "When may riders enter a carriage?",
    ),
    (
        "Station placement",
        "Generated settlements reserve a flat strip next to the market for a platform.",
        "Where should platform generation fit near settlements?",
        "How close should stops be to towns?",
    ),
    (
        "Track elevation",
        "Limit changes in grade between adjacent rails on a hill.",
        "How steep can a hill get between rails?",
        "Prevent trains from climbing excessive slopes",
    ),
    (
        "Route cache",
        "Evict all cached paths when track connectivity changes.",
        "Invalidate a path after track changes",
        "When should the itinerary be recomputed?",
    ),
    (
        "Schedule rollover",
        "Departures at midnight belong to the next local service day.",
        "Which service day owns midnight departures?",
        "Handle the timetable after twelve at night",
    ),
    (
        "Save migration",
        "Older worlds load with an empty train list and retain existing settlement identifiers.",
        "Do older worlds keep identifiers after adding trains?",
        "Open a legacy map without losing town IDs",
    ),
    (
        "Collision budget",
        "The physics thread must prepare terrain below the spawn point before floor checks begin.",
        "When do floor checks start below spawn?",
        "Why does the avatar fall through ground?",
    ),
    (
        "Coach capacity",
        "Each carriage owns a list of occupied positions. Count seated and standing passengers.",
        "Count standing passengers in each carriage",
        "Maximum riders allowed per wagon",
    ),
    (
        "Locomotive textures",
        "Keep the layered source artwork in the shared asset project and export the imported texture.",
        "Where does the source artwork for an engine belong?",
        "Which repository holds original train paint?",
    ),
    (
        "Visual validation",
        "Use an isolated graphical session and inspect a screenshot of the running scene.",
        "Can a screenshot from a graphical session replace a scene load?",
        "How do we prove the view actually rendered?",
    ),
    (
        "Export manifest",
        "Compare destination hashes before importing managed files from Studio.",
        "Check Studio hashes against managed files",
        "Detect drift in generated copies",
    ),
    (
        "Input mapping",
        "Rebind the interact action independently for a keyboard and a controller.",
        "Can I rebind the controller action separately?",
        "Change gamepad buttons without altering hotkeys",
    ),
    (
        "Review evidence",
        "Two reviewers must repeat the candidate tests in independent workspaces.",
        "Who repeats candidate tests in independent workspaces?",
        "How many approvals does a routine patch need?",
    ),
    (
        "Publication order",
        "Merge the source repository first. Recheck the consumer against the resulting revision.",
        "Should we merge the consumer first?",
        "Which codebase lands before the game?",
    ),
    (
        "Retry allowance",
        "Pause metered calls when the spending bound or subscription window is unknown.",
        "Can metered calls use an unknown spending bound?",
        "Avoid overages after credits run out",
    ),
    (
        "Worker cooldown",
        "Stop generation when memory pressure rises. Wait for sustained free capacity before restarting.",
        "Resume generation after high memory pressure",
        "When can a paused model run again?",
    ),
];

fn note(title: &str, text: &str) -> Action {
    Action::Knowledge {
        note: Note {
            title: title.into(),
            text: text.into(),
            links: vec![],
            evidence: vec![],
            alternatives: vec![],
        },
    }
}

#[derive(Default)]
struct Score {
    first: usize,
    top_three: usize,
    reciprocal: f64,
    micros: Vec<u128>,
}

impl Score {
    fn record(&mut self, position: Option<usize>, elapsed: std::time::Duration) {
        if let Some(index) = position {
            self.first += usize::from(index == 0);
            self.top_three += usize::from(index < 3);
            self.reciprocal += 1.0 / (index + 1) as f64;
        }
        self.micros.push(elapsed.as_micros());
    }
    fn report(&mut self, kind: &str) {
        self.micros.sort_unstable();
        let n = self.micros.len();
        println!(
            "{kind} · {} queries · {} first · {} top three · MRR {:.3} · p50 {} µs · p95 {} µs",
            n,
            self.first,
            self.top_three,
            self.reciprocal / n as f64,
            self.micros[n.div_ceil(2) - 1],
            self.micros[(n * 95).div_ceil(100) - 1]
        );
    }
}

fn measure(db: &Store, project: &str, truth: &[Id], budget: usize) -> Result<Vec<Vec<Id>>> {
    let view = db.view(project)?;
    println!("{budget} bytes");
    let mut ranks = Vec::new();
    let mut scores = [Score::default(), Score::default(), Score::default()];
    for (row, &(title, _, regular, indirect)) in CASES.iter().enumerate() {
        for (slot, query) in [title, regular, indirect].into_iter().enumerate() {
            let start = Instant::now();
            let hits = db.decisions(&view, query, budget)?;
            let elapsed = start.elapsed();
            assert!(
                hits.iter().all(|h| truth.contains(&h.id)),
                "out-of-scope match"
            );
            assert!(
                hits.iter()
                    .map(|h| h.text.len() + h.title.len())
                    .sum::<usize>()
                    <= budget
            );
            let rank = hits.iter().position(|h| h.id == truth[row]);
            scores[slot].record(rank, elapsed);
            if slot == 0 {
                assert_eq!(rank, Some(0), "exact title {title}");
            } else if slot == 1 {
                assert!(
                    rank.is_some_and(|r| r < 3),
                    "{title} missing from top three for {regular}"
                );
            }
            ranks.push(hits.into_iter().map(|h| h.id).collect());
        }
    }
    for (score, label) in scores.iter_mut().zip(["title", "overlap", "paraphrase"]) {
        score.report(label);
    }
    Ok(ranks)
}

#[test]
fn decision_retrieval_at_two_context_budgets_survives_rebuild() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("retrieval");
    let key = Identity::generate();
    let db = Store::open(&path, key.clone())?;
    let project = db.create(ProjectSpec::observe("Railway", "Build a line"))?;
    let other = db.create(ProjectSpec::observe("Other project", "Check visibility"))?;
    let mut truth = Vec::new();
    for &(title, text, regular, indirect) in CASES {
        truth.push(db.append(&project, note(title, text))?.hash());
        // Exact matches in another project and recent discussion are not
        // eligible to serve as the current project's accepted decisions.
        db.append(&other, note(regular, indirect))?;
        db.append(
            &project,
            Action::Message {
                channel: Channel::Project,
                agent: None,
                text: format!("{regular} {indirect}"),
            },
        )?;
    }
    let narrow = measure(&db, &project, &truth, 512)?;
    let full = measure(&db, &project, &truth, 4096)?;
    drop(db);
    let reopened = Store::open(&path, key)?;
    reopened.rebuild(&project)?;
    println!("After restart and rebuild");
    assert_eq!(measure(&reopened, &project, &truth, 512)?, narrow);
    assert_eq!(measure(&reopened, &project, &truth, 4096)?, full);
    Ok(())
}
