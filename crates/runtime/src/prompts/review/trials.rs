//! Opt-in local prompt comparisons. This module cannot change the prompts,
//! measurements or votes used by the daemon.
use super::*;

const RESULT: &str = "Judge the result after this edit. Source excerpts and removed (-) lines describe the old version. Replace removed lines with the numbered additions (+). A defect the edit fixes is not a remaining defect. Check every requirement on the new version. Compare a normal input with the most likely counterexample at a boundary or with one condition false. A passing check covers only its inputs. In two concise sentences of your own give the inputs, required outcome, actual outcome after the edit and any remaining violation. Cite a numbered edit in source_line. Set verdict to reject for a specific remaining violation, incomplete if uncertain, or approve only if the result meets every requirement. The verdict must agree with the evidence.";

const COMPARE: &str = "Review the resulting code. The source excerpts and removed (-) lines show the old version. Apply the added (+) lines. Check every requirement, including limits and missing conditions. A passing test covers only its inputs. In two or three concise sentences of your own, state the expected and actual behavior for a concrete input and describe any remaining defect. Cite a numbered edit in source_line. Choose a verdict consistent with this evidence. Reject a specific violation, approve only a correct and complete change, or choose incomplete if you cannot tell.";

pub(super) async fn run() -> Result<()> {
    use kithrail_inference::{Worker, WorkerConfig};
    let config = WorkerConfig {
        imported: None,
        executable: std::env::var("KITHRAIL_WORKER")?.into(),
        model: std::env::var("KITHRAIL_MODEL_ID")?,
        weights: std::env::var("KITHRAIL_WEIGHTS")?.into(),
        threads: 4,
        gpu: std::env::var("KITHRAIL_TEST_GPU").as_deref() == Ok("1"),
    };
    ensure!(
        kithrail_inference::catalog()?
            .iter()
            .any(|m| m.name == config.model && m.skills.iter().any(|s| s == "review")),
        "select a review model"
    );
    let cancel = tokio_util::sync::CancellationToken::new();
    let mut worker = Worker::launch(&config, &cancel).await?;
    let mut misses = vec![];
    // Compare instructions without altering real votes.
    let experiment = std::env::var("KITHRAIL_REVIEW_TRIAL").unwrap_or_else(|_| "standard".into());
    ensure!(
        matches!(
            experiment.as_str(),
            "standard"
                | "behavior"
                | "retry"
                | "blind"
                | "trace"
                | "cases"
                | "compare"
                | "optional"
                | "items"
                | "result"
        ),
        "unknown review experiment"
    );
    let rust = std::env::var_os("KITHRAIL_REVIEW_RUST").is_some();
    let priority = std::env::var_os("KITHRAIL_REVIEW_PRIORITY").is_some();
    ensure!(!(priority && rust), "select just one review set");
    let cases = if priority {
        crate::tests::publication::priority_examples()?
    } else if rust {
        crate::benchmark::review::rust_examples()
    } else {
        crate::benchmark::review::cases(std::env::var_os("KITHRAIL_REVIEW_HOLDOUT").is_some())
    };
    let grant = std::env::var_os("KITHRAIL_REVIEW_SUGGESTIONS").map(|_| digest("fixture"));
    for (case, data, edit, correct) in cases {
        let max = if rust || priority { 1024 } else { 384 };
        let mut request = review_code(&data, max)?;
        if experiment == "behavior" {
            request = review_code_after(&data, max, Some(ReviewProblem::CopiedSource))?;
        } else if experiment == "result" {
            request.prompt.system = format!("{RULES}\n{RESULT}");
        } else if experiment == "compare" {
            // Keep the same test summaries, budget, schema and answer key.
            request.prompt.system = format!("{RULES}\n{COMPARE}");
        } else if experiment == "retry" {
            // The live retry after an invalid suggestion removes the
            // invitation and includes only fixed broker guidance.
            ensure!(grant.is_none(), "a retry must not invite suggestions");
            request.prompt.system.push(' ');
            request
                .prompt
                .system
                .push_str(ReviewProblem::FollowUp.guidance());
        } else if !matches!(experiment.as_str(), "standard" | "optional" | "items") {
            let mut payload: Value = serde_json::from_str(&request.prompt.prompt)?;
            payload.as_object_mut().unwrap().remove("reproduction");
            request.prompt.prompt = payload.to_string();
            if experiment == "cases" {
                request.prompt.system = format!(
                    "{RULES}\nIndependently look for defects in the added (+) code. The removed (-) code is gone. Pick three different concrete examples to expose likely errors. Include exact limits and cases where only one requirement is violated. For each example, first state the input values, then the required result, then evaluate the new code literally. Compare the two results. Base your explanation on these examples and the edited operation. Cite its number in source_line. Reject if any example exposes a defect. Approve only if all requirements hold. Use incomplete if you cannot tell."
                );
                let sample = object(json!({"input":text(),"required":text(),"result":text()}));
                let schema = request.prompt.schema.as_mut().unwrap();
                schema["properties"]["cases"] =
                    json!({"type":"array","items":sample,"minItems":3,"maxItems":3});
                schema["required"]
                    .as_array_mut()
                    .unwrap()
                    .insert(0, json!("cases"));
                request.prompt.max_tokens = 512;
            } else if experiment == "trace" {
                request.prompt.system = format!(
                    "{RULES}\nCheck the added (+) lines for a counterexample. Ignore removed (-) lines. Test each condition separately by hand. For comparisons, try the exact limit as well as values on each side. Hold other conditions true so they cannot hide an error. Start evidence with a concrete input, what the requirement expects, and what the changed code actually returns. Check each missing guard. Cite the numbered edit in source_line. Set verdict last. Reject for any mismatch. Approve only if the new behavior meets every requirement. Choose incomplete if you cannot tell."
                );
            }
        }
        let base = request.prompt.system.len();
        let mut request = request.with_suggestions(grant.as_deref());
        if experiment == "behavior" {
            request.prompt.system.push(' ');
            request
                .prompt
                .system
                .push_str(ReviewProblem::CopiedSource.guidance());
        }
        if experiment == "optional" {
            ensure!(
                grant.is_some(),
                "set KITHRAIL_REVIEW_SUGGESTIONS for the optional trial"
            );
            request.prompt.system.truncate(base);
            request.prompt.system.push_str(" Decide the verdict on the current change alone. A required fix means reject. Optional improvements have no effect on this decision. Leave follow_up and verification as empty strings unless you approve and have a separate useful improvement in scope. In that case give two distinct short sentences, the improvement in follow_up and a concrete way to check it in verification.");
        }
        if experiment == "items" {
            ensure!(
                grant.is_some(),
                "the list comparison requires a suggestion grant"
            );
            request.prompt.system.truncate(base);
            request.prompt.system.push_str(" Use an empty follow_up list [] by default. A required fix belongs in a rejection. Only for an approval with a separate useful routine improvement in scope, include one item with a concrete action in title and an independent check in verification. Keep praise and explanations out of this list.");
            let item = object(json!({
                "title":{"type":"string","minLength":8,"maxLength":256},
                "verification":{"type":"string","minLength":8,"maxLength":512}
            }));
            let schema = request.prompt.schema.as_mut().unwrap();
            let mut fields = schema["properties"].clone();
            fields.as_object_mut().unwrap().remove("verification");
            fields["follow_up"] = json!({"type":"array","items":item,"maxItems":1});
            *schema = object(fields);
        }
        let response = worker.generate(&request.prompt, &cancel).await?;
        let observation = if experiment == "items" {
            // The test uses the same validation and scoring as a real
            // review after checking the new representation independently.
            let mut body: Value = serde_json::from_str(&response.text)?;
            let items = body
                .as_object_mut()
                .context("expected a code review object")?
                .remove("follow_up")
                .context("missing list")?;
            match items.as_array().map(Vec::as_slice) {
                Some([]) => request.decode(&body.to_string()),
                Some([item]) if item.as_object().is_some_and(|row| row.len() == 2) => {
                    body["follow_up"] = item["title"].clone();
                    body["verification"] = item["verification"].clone();
                    request.decode(&body.to_string())
                }
                _ => Err(ReviewProblem::FollowUp),
            }
        } else if experiment == "cases" {
            let mut body: Value = serde_json::from_str(&response.text)?;
            let samples = body
                .as_object_mut()
                .context("missing observation")?
                .remove("cases")
                .context("missing examples")?;
            ensure!(
                samples.as_array().is_some_and(|x| x.len() == 3),
                "expected three examples"
            );
            request.decode(&body.to_string())
        } else {
            request.decode(&response.text)
        };
        println!(
            "{} | {experiment} | {case} | {} tokens | {} ms | {}",
            config.model, response.output, response.millis, response.text
        );
        if let Err(reason) = &observation {
            println!("{case} | response refused | {reason}");
        }
        let expected = if priority {
            format!("+{edit}")
        } else {
            format!("+    return {edit}")
        };
        if !observation.is_ok_and(|(decision, citation)| {
            citation == expected && decision.approve == correct && (correct || decision.blocking)
        }) {
            misses.push(case);
        }
    }
    worker.stop().await;
    ensure!(misses.is_empty(), "missed cases: {misses:?}");
    Ok(())
}
