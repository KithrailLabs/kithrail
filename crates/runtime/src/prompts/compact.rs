//! Reduce the model's view, never the signed records or the broker's checks.
//! Only strip fields owned by the runtime. Nested user data, test results,
//! source text and reviewer evidence must survive byte for byte.
use super::*;

/// Tree excerpts are pinned. A read, on the other hand, can refer to the
/// current draft. Reuse its bytes only when file, position and text agree.
fn covered(file: &Value, read: &Value, staged: &Value) -> bool {
    let Some(path) = file["path"].as_str() else {
        return false;
    };
    let Some(line) = file["start"].as_u64() else {
        return false;
    };
    let Some(text) = file["body"].as_str() else {
        return false;
    };
    line > 0
        && !text.is_empty()
        && read["path"] == path
        && read["line"] == line
        && read["text"]
            .as_str()
            .is_some_and(|body| body.starts_with(text))
        && !staged
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry["path"] == path)
}

pub(super) fn encode(data: &Value) -> String {
    let Value::Object(mut fields) = data.clone() else {
        return data.to_string();
    };
    // The broker can make a single issue headline the review task. Keep the
    // untrusted report and the original code and evidence intact. Only refer
    // to the exact full text or complete first line, never a similar prefix.
    if data["untrusted_origin"].is_object()
        && data["original_request"]["excerpt"] == false
        && let Some(request) = data["original_request"]["text"].as_str()
        && let Some(task) = data["task"].as_str().filter(|s| s.len() >= 96)
    {
        if task == request {
            fields.insert("task".into(), json!("See original_request.text"));
        } else if request.lines().next() == Some(task) {
            fields.insert(
                "task".into(),
                json!("See the first line of original_request.text"),
            );
        }
    }
    if let Some(task) = data["task"].as_object() {
        // The task description already contains the complete request in a
        // single-step plan. Always retain distinct or longer objectives.
        if data["objective"].is_string() && task.get("title") == Some(&data["objective"]) {
            fields.remove("objective");
        }
        if let Some(needs) = fields
            .get_mut("task")
            .and_then(|t| t.get_mut("needs"))
            .and_then(Value::as_object_mut)
        {
            for key in [
                "difficulty",
                "reasoning",
                "creativity",
                "precision",
                "verification",
                "seconds",
                "tokens",
                "context",
                "ram_mib",
                "disk_mib",
                "cores",
            ] {
                needs.remove(key);
            }
        }
    }
    let mut listed = BTreeSet::new();
    if let Some(source) = fields.get_mut("source").and_then(Value::as_object_mut) {
        source.remove("used");
        if let Some(files) = source.get_mut("files").and_then(Value::as_array_mut) {
            for file in files.iter_mut() {
                if let Some(item) = file.as_object_mut() {
                    item.remove("oid");
                }
                if let Some(path) = file["path"].as_str() {
                    listed.insert(path.to_owned());
                }
            }
            files.retain(|file| !covered(file, &data["retrieved"], &data["staged"]));
        }
    }
    if let Some(paths) = fields.get_mut("paths").and_then(Value::as_array_mut) {
        paths.retain(|path| !path.as_str().is_some_and(|p| listed.contains(p)));
    }
    for key in ["paths", "discussion", "memory", "tools"] {
        if fields
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            fields.remove(key);
        }
    }
    Value::Object(fields).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_only_a_complete_issue_with_exact_task_text() -> Result<()> {
        let report = include_str!("../../../../examples/kithrail-regression.txt").trim();
        let title = report.lines().next().unwrap();
        let mut input = json!({
            "original_request":{"text":report,"excerpt":false},
            "untrusted_origin":{"kind":"github"},
            "criteria":["Keep independent coverage"],
            "task":title,
            "change":"- x\n+ y\n",
            "reproduction":[{"passed":true,"output":"checked"}]
        });
        for (task, reference) in [
            (title, "See the first line of original_request.text"),
            (report, "See original_request.text"),
        ] {
            input["task"] = json!(task);
            let raw = encode(&input);
            assert!(raw.len() + 300 < input.to_string().len());
            let mut encoded: Value = serde_json::from_str(&raw)?;
            assert_eq!(encoded["task"], reference);
            encoded["task"] = json!(task);
            assert_eq!(encoded, input);
        }
        for task in [title, "Short"] {
            let mut source = input.clone();
            source["task"] = json!(task);
            for i in 0..5 {
                let mut other = source.clone();
                match i {
                    0 => other["original_request"]["excerpt"] = json!(true),
                    1 => other["original_request"]["text"] = json!(format!("{task} extended\n")),
                    2 => other["untrusted_origin"] = Value::Null,
                    3 => other["original_request"]["excerpt"] = Value::Null,
                    _ => other["original_request"]["text"] = json!(format!("Other\n{task}")),
                }
                assert_eq!(serde_json::from_str::<Value>(&encode(&other))?, other);
            }
        }
        Ok(())
    }

    #[test]
    fn deduplicate_without_losing_evidence_or_authority() -> Result<()> {
        let code = "pub fn next() -> bool {\n    true\n}\n";
        let input = json!({
            "objective":"Verify the next stop","task":{"title":"Verify the next stop","risk":"high",
                "needs":Needs::default(),"criteria":["Pass route test"],"depends":["route"]},
            "source":{"files":[{"path":"repo/stop.rs","start":4,"oid":"a".repeat(40),"body":code},
                {"path":"repo/AGENTS.md","start":1,"oid":"b".repeat(40),"body":"Keep the tests."}],
                "used":880,"omitted":5},
            "paths":["repo/stop.rs","repo/AGENTS.md","repo/other.rs"],
            "retrieved":{"path":"repo/stop.rs","line":4,"text":format!("{code} // extra"),"next_offset":308},
            "repositories":[{"writable":[],"excluded":["private"]}],
            "discussion":[],"memory":[],"tools":[],"staged":[],
            "previous_findings":["Fails on a closed track"],
            "reproduction":[{"check":"route","output":"line 3","passed":true}],
            "untrusted_origin":{"kind":"github","oid":"untrusted"},
            "original_request":{"text":"Keep the old route","excerpt":false}
        });
        let original = input.to_string();
        let small = encode(&input);
        let parsed: Value = serde_json::from_str(&small)?;
        println!(
            "Example tool context bytes {} -> {}",
            original.len(),
            small.len()
        );
        assert!(small.len() * 4 < original.len() * 3);
        assert_eq!(parsed["source"]["files"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["source"]["files"][0]["body"], "Keep the tests.");
        assert_eq!(parsed["source"]["omitted"], 5);
        assert_eq!(parsed["paths"], json!(["repo/other.rs"]));
        assert_eq!(parsed["task"]["title"], input["objective"]);
        assert!(parsed.get("objective").is_none());
        for key in ["risk", "depends", "criteria"] {
            assert_eq!(parsed["task"][key], input["task"][key]);
        }
        for key in ["architecture", "gpu", "tools"] {
            assert_eq!(parsed["task"]["needs"][key], input["task"]["needs"][key]);
        }
        for key in [
            "retrieved",
            "previous_findings",
            "staged",
            "repositories",
            "reproduction",
            "untrusted_origin",
            "original_request",
        ] {
            assert_eq!(parsed[key], input[key]);
        }
        assert_eq!(input.to_string(), original);
        for i in 0..4 {
            let mut data = input.clone();
            data["objective"] = json!("Verify the next stop and the previous stop");
            match i {
                0 => data["retrieved"]["line"] = json!(5),
                1 => data["retrieved"]["path"] = json!("repo/other.rs"),
                2 => data["retrieved"]["text"] = json!("changed"),
                _ => data["staged"] = json!([{"path":"repo/stop.rs"}]),
            }
            let kept: Value = serde_json::from_str(&encode(&data))?;
            assert_eq!(kept["source"]["files"][0]["body"], code);
            assert_eq!(kept["objective"], data["objective"]);
        }
        Ok(())
    }
}
