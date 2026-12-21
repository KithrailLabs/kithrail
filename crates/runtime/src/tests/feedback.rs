use super::*;
use kithrail_isolation::Report;

/// Construct an in-memory projection from the board's real candidate.
/// Only the encrypted diagnostic objects are inserted in the test store.
pub(super) fn corrective_context(rt: &Runtime, mut view: View, id: &str) -> Result<()> {
    let seed = view.candidates.remove(id).unwrap();
    view.spec = kithrail_project::kithrail_template(false)?;
    let task = &view.tasks[&seed.task];
    let check = &view.spec.checks[0];
    for (key, created, message) in [
        ("z", 1, "outdated diagnosis"),
        ("y", 2, "earlier diagnosis"),
        ("b", 3, "latest diagnosis"),
        ("a", 4, "latest diagnosis"),
        ("e", 5, "wrong epoch"),
        ("f", 6, "wrong task round"),
        ("g", 7, "invalidated by prerequisite"),
    ] {
        let mut item = seed.clone();
        item.spec = digest(&view.spec);
        item.id = key.into();
        item.created = created;
        match key {
            "e" => item.epoch += 1,
            "f" => item.round += 1,
            "g" => item.invalidated_by = Some("prior task".into()),
            _ => {}
        }
        let report = Report {
            version: 2,
            spec: item.spec.clone(),
            artifact: item.artifact.clone(),
            check: check.name.clone(),
            recipe: digest(check),
            status: 1,
            stdout: String::new(),
            stderr: message.into(),
            truncated: false,
            millis: 1,
            screenshot: None,
            reviewer: None,
        };
        for (check, reviewer) in [
            ("another check", None),
            (&*report.check, Some("another reviewer".to_string())),
            (&*report.check, None),
        ] {
            let mut proof = report.clone();
            if check != report.check || reviewer.is_some() {
                proof.stderr = "mismatched report".into();
            }
            proof.reviewer = reviewer;
            item.checks.push(Finding {
                failure: None,
                check: check.into(),
                passed: false,
                proof: rt.db.put(&view.project, &serde_json::to_vec(&proof)?)?,
            });
        }
        view.candidates.insert(item.id.clone(), item);
    }
    let notes = rt.previous_findings(&view, task);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].ends_with("latest diagnosis"));
    assert!(notes[1].ends_with("earlier diagnosis"));

    // The local inspector must re-evaluate a linked receipt. A peer setting
    // the "passed" flag on zero-exit output cannot make a mismatch disappear.
    let mut item = seed;
    view.spec.checks[0].expected_stdout = Some("Closed".into());
    let check = &view.spec.checks[0];
    item.spec = digest(&view.spec);
    let mut report = Report {
        version: 2,
        spec: item.spec.clone(),
        artifact: item.artifact.clone(),
        check: check.name.clone(),
        recipe: digest(check),
        status: 0,
        stdout: "Open\n".into(),
        stderr: "All tests passed".into(),
        truncated: false,
        millis: 1,
        screenshot: None,
        reviewer: None,
    };
    for case in ["mismatch", "matched", "wrong author", "other artifact"] {
        if case != "mismatch" {
            report.stdout = "Closed\n".into();
        }
        report.reviewer = (case == "wrong author").then(|| "substitute".into());
        if case == "other artifact" {
            report.artifact = "other".into();
        }
        let bytes = serde_json::to_vec(&report)?;
        let proof = rt.db.put(&view.project, &bytes)?;
        item.checks = vec![Finding {
            failure: None,
            check: check.name.clone(),
            passed: true,
            proof: proof.clone(),
        }];
        view.candidates.insert(item.id.clone(), item.clone());
        let inspected = control::inspect_receipt(&view, &proof, &bytes);
        if case == "wrong author" {
            assert!(inspected.is_err());
            continue;
        }
        let result = inspected?;
        assert_eq!(result["expected_stdout"], "Closed");
        assert_eq!(result["problem"].is_null(), case == "matched", "{result}");
        if case == "mismatch" {
            assert!(
                result["problem"]
                    .as_str()
                    .unwrap()
                    .contains("line 1, column 1")
            );
        }
    }
    Ok(())
}
