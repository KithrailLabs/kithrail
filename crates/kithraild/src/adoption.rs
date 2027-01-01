//! Owner confirmation for a proposal already committed through a separate Git workflow.
use super::*;
use kithrail_core::{ExternalCommit, digest};

pub(super) fn run(
    project: &str,
    candidate: &str,
    approval: Option<&str>,
    mut send: impl FnMut(&Value) -> Result<Value>,
) -> Result<Value> {
    let mut request = json!({"op":"adoption","project":project,"candidate":candidate});
    let mut preview = send(&request)?;
    let commits: Vec<ExternalCommit> =
        serde_json::from_value(preview["commits"].take()).context("missing committed proposal")?;
    ensure!(!commits.is_empty(), "no committed changes to record");
    let expected = digest(&("proposal-adoption/v1", project, candidate, &commits));
    let Some(approval) = approval else {
        return Ok(
            json!({"project":project,"candidate":candidate,"commits":commits,"approval":expected}),
        );
    };
    ensure!(
        approval == expected,
        "proposal or commits changed. Inspect the committed proposal again"
    );
    // The publisher inspects the branch tips again against these exact commits.
    // A new inspection alone must never acknowledge an unreviewed tip.
    request["expected"] = json!(commits);
    send(&request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply() -> Value {
        json!({"commits":[
            {"repo":"shared","base":"a","commit":"b","tree":"c"},
            {"repo":"app","base":"d","commit":"e","tree":"f"}
        ]})
    }

    #[test]
    fn preview_is_read_only_and_confirmation_pins_every_commit() -> Result<()> {
        let read = json!({"op":"adoption","project":"project","candidate":"revision"});
        let mut calls = vec![];
        let mut send = |request: &Value| {
            calls.push(request.clone());
            Ok(reply())
        };
        let preview = run("project", "revision", None, &mut send)?;
        assert_eq!(preview["commits"], reply()["commits"]);
        let approval = preview["approval"].as_str().unwrap();
        assert_eq!(
            run("project", "revision", Some(approval), &mut send)?,
            reply()
        );
        let mut confirm = read.clone();
        confirm["expected"] = reply()["commits"].clone();
        assert_eq!(calls, [read.clone(), read, confirm]);
        Ok(())
    }

    #[test]
    fn stale_or_incomplete_preview_never_records_an_adoption() -> Result<()> {
        let preview = run("project", "revision", None, |_| Ok(reply()))?;
        let approval = preview["approval"].as_str().unwrap();
        let mut changed = reply();
        changed["commits"][1]["commit"] = json!("later");
        for (project, candidate, response) in [
            ("other", "revision", reply()),
            ("project", "other", reply()),
            ("project", "revision", changed),
            ("project", "revision", json!({"commits":[]})),
            ("project", "revision", json!({})),
        ] {
            assert!(
                run(project, candidate, Some(approval), |request| {
                    assert!(request.get("expected").is_none());
                    Ok(response.clone())
                })
                .is_err()
            );
        }
        Ok(())
    }
}
