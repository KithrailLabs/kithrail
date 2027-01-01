//! Optional isolated comparison using a fixed public example. Never supplies
//! user work, credentials or a project profile to the inference worker.
use super::*;

const GUIDE: &str = concat!(
    "Keep the passenger guide complete with short, plain English station notices. ",
    "The Sunrise timetable notice is missing. The Sunrise train runs from Alder station to Birch station. ",
    "There is no bicycle boarding notice for Millbrook. At Millbrook, passengers with bicycles use the rear carriage. ",
    "Maintain one missing notice per update. Each notice must stand alone and use only its stated facts. ",
    "Verify each notice against the corresponding sentence in this guide."
);

async fn isolated_worker() -> Result<(
    kithrail_inference::Worker,
    tokio_util::sync::CancellationToken,
)> {
    use kithrail_inference::{Worker, WorkerConfig};
    let config = WorkerConfig {
        imported: None,
        executable: std::env::var("KITHRAIL_WORKER")?.into(),
        model: std::env::var("KITHRAIL_MODEL_ID")?,
        weights: std::env::var("KITHRAIL_WEIGHTS")?.into(),
        threads: 2,
        gpu: false,
    };
    let cancel = tokio_util::sync::CancellationToken::new();
    Ok((Worker::launch(&config, &cancel).await?, cancel))
}

#[tokio::test]
#[ignore = "uses the verified local inference sandbox and weights"]
async fn private_document_discovery() -> Result<()> {
    let (mut worker, cancel) = isolated_worker().await?;
    let mut data = json!({"project":"Passenger guide","vision":GUIDE,"repositories":[],"memory":[],
        "source":{"files":[],"used":0,"omitted":0},"paths":[],"tools":[],"checks":[],"existing":[]});
    let mut covered = Vec::new();
    let mut topics = std::collections::BTreeSet::new();
    for _ in 0..2 {
        let selected = covered.iter().map(String::as_str).collect::<Vec<_>>();
        let prompt = discover(&data, &selected);
        let r = worker.generate(&prompt, &cancel).await?;
        let op = crate::renewals::discovery::validate(&r.text, GUIDE, &prompt, |_| false)
            .map_err(|outcome| anyhow::anyhow!(outcome.message()))?;
        covered.push(op.reference.clone());
        ensure!(
            substantive(&op.title)
                && op.title.len() <= 256
                && substantive(&op.evidence)
                && op.evidence.len() >= 32
                && GUIDE.contains(&op.reference)
                && substantive(&op.reference),
            "invalid proposal"
        );
        let words = op.title.to_lowercase();
        let topic = match (words.contains("sunrise"), words.contains("millbrook")) {
            (true, false) => "timetable",
            (false, true) => "cycling",
            _ => bail!("unclear subject"),
        };
        ensure!(topics.insert(topic), "repeated work");
        println!(
            "Document discovery, {} tokens, {} ms, {topic}",
            r.output, r.millis
        );
        data["existing"]
            .as_array_mut()
            .unwrap()
            .push(json!(op.title));
    }
    worker.stop().await;
    Ok(())
}

fn commission(title: &str, quote: &str, reason: &str) -> (View, Task, Value) {
    let mut view = View::default();
    view.spec.name = "Passenger guide".into();
    view.spec.vision = GUIDE.into();
    let objective = Objective {
        id: "request".into(),
        title: title.into(),
        priority: Priority::Improvement,
        revision: 1,
        created: 1,
        planned: true,
    };
    let task = Task {
        id: "write".into(),
        objective: objective.id.clone(),
        revision: 1,
        priority: objective.priority,
        created: 1,
        round: 1,
        work: Work {
            key: "work1".into(),
            title: title.into(),
            criteria: vec![format!(
                "Demonstrate the requested outcome for “{title}” with reproducible evidence."
            )],
            domain: "docs".into(),
            depends: vec![],
            risk: Risk::Routine,
            needs: Needs::default(),
        },
        accepted: None,
        question: None,
        cancelled: false,
    };
    let note = Note {
        title: title.into(),
        text: format!("{reason}\n\nReference · {quote}"),
        links: vec![objective.id.clone(), "discoverer".into()],
        evidence: vec![],
        alternatives: vec![],
    };
    let mut data = json!({"project":view.spec.name,"vision":GUIDE,"task":task.work,
        "objective":title,"memory":[{"id":"proposal","text":note.text}]});
    view.maintenance.insert(
        objective.id.clone(),
        MaintenanceSource {
            agent: "discoverer".into(),
            note: "proposal".into(),
            renewal: None,
            last_delivery: None,
        },
    );
    view.knowledge.insert("proposal".into(), note);
    view.objectives.insert(objective.id.clone(), objective);
    view.tasks.insert(task.id.clone(), task.clone());
    prepare_document(&view, &task, &mut data);
    (view, task, data)
}

const TITLE: &str = "Add the Sunrise timetable notice to the passenger guide";
const QUOTE: &str = "The Sunrise timetable notice is missing.";
const REASON: &str =
    "The Sunrise timetable notice is missing and should be added to the passenger guide.";
const FACT: &str = "The Sunrise train runs from Alder station to Birch station.";

#[test]
fn a_missing_notice_requires_the_finished_copy_and_preserves_the_proposal() -> Result<()> {
    let (view, task, mut data) = commission(TITLE, QUOTE, REASON);
    assert!(view.knowledge["proposal"].text.starts_with(REASON));
    for copy in [
        QUOTE,
        REASON,
        &REASON.to_uppercase(),
        &REASON.replace(' ', "  "),
        &format!("## Sunrise timetable notice\n{REASON}"),
        &format!("# Passenger guide\n> {QUOTE}"),
        "The Sunrise train runs from Birch station to Alder station.",
    ] {
        assert!(submitted_problem(&view, &task, copy).is_some());
    }
    assert!(submitted_problem(&view, &task, FACT).is_none());
    assert_eq!(data["memory"], json!([]));
    assert_eq!(data["notice_source"], FACT);
    let local = draft(&data, 512, true);
    assert!(local.prompt.contains(FACT) && !local.prompt.contains(REASON));
    data["task"] = json!(TITLE);
    data["change"] = json!(FACT);
    let review = review_document(&data, 512)?.prompt;
    assert!(
        review.prompt.contains(FACT)
            && review.prompt.contains(GUIDE)
            && !review.prompt.contains(REASON)
    );
    let (view, task, data) = commission("Quote exactly the Sunrise notice issue", QUOTE, REASON);
    assert_eq!(data["notice_source"], Value::Null);
    assert_eq!(submitted_problem(&view, &task, REASON), None);
    Ok(())
}

#[tokio::test]
#[ignore = "uses the verified local inference sandbox and weights"]
async fn private_maintenance_writer() -> Result<()> {
    let (mut worker, cancel) = isolated_worker().await?;
    for (title, quote, reason, required) in [
        (TITLE, QUOTE, REASON, ["sunrise", "alder", "birch"]),
        (
            "Write a bicycle boarding notice for Millbrook",
            "There is no bicycle boarding notice for Millbrook.",
            "The bicycle boarding notice for Millbrook is missing. Provide a new notice.",
            ["millbrook", "bicycle", "rear"],
        ),
    ] {
        let (view, task, data) = commission(title, quote, reason);
        let request = draft(&data, 1024, true);
        let r = worker.generate(&request, &cancel).await?;
        let answer = serde_json::from_str::<Draft>(&r.text)?.document;
        println!(
            "Private synthetic notice {} tokens, {} ms, {answer}",
            r.output, r.millis
        );
        ensure!(
            submitted_problem(&view, &task, &answer).is_none()
                && required
                    .iter()
                    .all(|token| answer.to_lowercase().contains(token)),
            "The answer failed its source check"
        );
    }
    worker.stop().await;
    Ok(())
}

#[test]
fn ambiguous_stale_and_revised_requests_do_not_promote_a_fact() {
    let (mut view, mut task, _) = commission(TITLE, QUOTE, REASON);
    let prepare = |view: &View, task: &Task| {
        let mut data = json!({"task":task.work,"vision":view.spec.vision});
        prepare_document(view, task, &mut data);
        data
    };
    view.spec
        .vision
        .push_str(" The Sunrise departure time varies on Fridays.");
    assert!(prepare(&view, &task)["notice_source"].is_null());
    view.spec.vision = FACT.into();
    assert!(prepare(&view, &task)["notice_source"].is_null());
    view.spec.vision = GUIDE.into();
    task.revision = 2;
    assert!(prepare(&view, &task)["notice_source"].is_null());
    task.revision = 1;
    let mut abbreviated = json!({"vision":QUOTE});
    prepare_document(&view, &task, &mut abbreviated);
    assert!(abbreviated["notice_source"].is_null());
}

#[test]
fn facts_stay_visible_while_the_open_gap_restricts_new_suggestions() {
    let fact = "Sunday hours run from noon until dusk.";
    let prior = "Weekday visitor instructions are missing.";
    let gap = "There is no Sunday visitor guide.";
    let sample = discover(
        &json!({"vision":format!("{prior} {fact} {gap}"),"repositories":[]}),
        &[prior],
    );
    assert!(sample.prompt.contains(fact) && !sample.prompt.contains(prior));
    assert_eq!(
        sample.schema.unwrap()["properties"]["reference"]["enum"],
        json!(["", gap])
    );
}

#[test]
fn exact_vision_quotes_and_omitted_prior_passages_apply_only_to_documents() {
    let old = "Mention the library return desk.";
    let next = "The library guide needs version 1.3 of the form.";
    let mut data = json!({"project":"Library","vision":format!("No fees. {old}\n{next}"),
        "repositories":[],"existing":["Write a short return notice"],"memory":[]});
    let doc = discover(&data, &[old]);
    let context: Value = serde_json::from_str(&doc.prompt).unwrap();
    assert_eq!(context["vision"], format!("No fees. {next}"));
    assert_eq!(context["existing"], data["existing"]);
    assert_eq!(
        doc.schema.unwrap()["properties"]["reference"]["enum"],
        json!(["", next])
    );
    data["repositories"] = json!([{"name":"book"}]);
    let software = discover(&data, &[old]);
    assert!(software.prompt.contains(old));
    assert_eq!(software.schema.unwrap()["properties"]["reference"], text());
}

#[test]
fn bounded_passages_retain_long_rules_and_international_punctuation() {
    let long = "Shared instructions ".repeat(80);
    let instruction = "ご乗車の前にこの説明をお読みください。";
    let sample = discover(
        &json!({"vision":format!("{long}\n{instruction}\nNo fees."),"repositories":[]}),
        &[],
    );
    assert!(sample.prompt.contains(long.trim()) && sample.prompt.contains("No fees."));
    assert_eq!(
        sample.schema.unwrap()["properties"]["reference"]["enum"],
        json!(["", instruction])
    );
}
