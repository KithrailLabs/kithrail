//! Keep approval for scheduler authority and changing payment conditions
//! in the native owner dialog. The renderer cannot supply a public-key
//! file path, a signing key, a wallet, dialog text or approval.
use crate::consent::{Prompt, Review, present};
use anyhow::{Context, Result, bail, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};

pub mod hold;
pub mod intake;
pub mod objective;
pub mod pickup;
pub mod pin;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    project: String,
    objective: String,
    expected: String,
}

fn identifier(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn hold_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn payment_terms(row: &Value) -> Result<&'static str> {
    Ok(match row["mode"].as_str() {
        Some("reward") => "KITH reward eligibility",
        Some("funded") => "External funding",
        Some("personal") => "Personal work",
        Some("volunteer") => "Volunteer work",
        _ => bail!("Unknown payment terms"),
    })
}

impl Hold {
    fn matches(&self, row: &Value) -> bool {
        row["project"] == self.project && row["objective"] == self.objective
    }

    fn check(&self) -> Result<()> {
        ensure!(
            identifier(&self.project) && identifier(&self.objective) && hold_digest(&self.expected),
            "Inspect this device's current payment holds again"
        );
        Ok(())
    }

    fn review(&self, status: &Value) -> Result<Review> {
        self.check()?;
        let active = status["active"]
            .as_array()
            .context("Missing scheduler status")?;
        ensure!(
            !active.iter().any(|row| self.matches(row)),
            "Stop the active permit first"
        );
        let mut holds = status["holds"]
            .as_array()
            .context("Missing holds")?
            .iter()
            .filter(|row| self.matches(row));
        let current = holds
            .next()
            .context("This objective is no longer on hold")?;
        ensure!(
            holds.next().is_none() && current["expected"] == self.expected,
            "This payment hold changed. Review it again"
        );
        let terms = payment_terms(current)?;
        Ok(Review {
            title: "Resume this objective without payment?".into(),
            detail: format!(
                "This computer can continue the objective under ordinary project and provider permissions. Further work may earn nothing. Existing agreements and spending limits stay unchanged.\n\nCurrent terms · {terms}\nProject {}\nObjective {}",
                self.project, self.objective
            ),
            button: "Allow unpaid work",
            request: json!({"op":"farm","request":{"action":"release","project":self.project,
                "objective":self.objective,"expected":self.expected,"acknowledge_unpaid":true}}),
        })
    }

    fn plan_request(&self) -> Result<Value> {
        self.check()?;
        Ok(
            json!({"op":"farm","request":{"action":"plan_held","project":self.project,
            "objective":self.objective,"expected":self.expected}}),
        )
    }

    fn plan_review(&self, preview: &Value) -> Result<Review> {
        let mut request = self.plan_request()?;
        ensure!(
            self.matches(preview)
                && preview["expected"] == self.expected
                && preview["applied"] == false
                && preview["approval"].as_str().is_some_and(hold_digest),
            "The payment hold changed. Review the current objective again"
        );
        let revision = preview["revision"]
            .as_u64()
            .filter(|n| (1..=u64::from(u32::MAX)).contains(n))
            .context("Missing objective revision")?;
        let terms = payment_terms(preview)?;
        let tasks = preview["tasks"].as_array().context("Missing task plan")?;
        ensure!(
            (1..=128).contains(&tasks.len())
                && tasks
                    .iter()
                    .all(|task| task["key"].as_str().is_some_and(identifier)
                        && task["title"].is_string()
                        && task["criteria"].as_array().is_some_and(|c| !c.is_empty())),
            "Unexpected task plan"
        );
        // Keep all project prose out of the system dialog. Only Core's
        // confirmation token binds this exact plan to the reviewed revision.
        request["request"]["approval"] = preview["approval"].clone();
        Ok(Review {
            title: "Create and share this task plan?".into(),
            detail: format!(
                "Project {}\nObjective {}\nRevision {revision} · Tasks {}\nCurrent terms · {terms}\n\nCreating the plan uses fixed rules and spends nothing. It calls no provider and grants no permission to run work here. This computer keeps the payment hold. Other authorized peers can act on the shared tasks.",
                self.project,
                self.objective,
                tasks.len()
            ),
            button: "Create and share plan",
            request,
        })
    }
}

async fn exchange(request: Value) -> Result<Value> {
    tokio::task::spawn_blocking(move || rpc(&home(), &request)).await?
}

fn check_plan_receipt(mut preview: Value, applied: Value) -> Result<bool> {
    preview["applied"] = json!(true);
    ensure!(
        applied == preview,
        "Could not confirm the shared plan. Check the latest tasks and payment hold"
    );
    Ok(true)
}

async fn plan(window: &tauri::WebviewWindow, hold: Hold) -> Result<bool> {
    let _prompt = Prompt::claim()?;
    let preview = exchange(hold.plan_request()?).await?;
    let review = hold.plan_review(&preview)?;
    let Some(approved) = present(window, review).await.map_err(anyhow::Error::msg)? else {
        return Ok(false);
    };
    check_plan_receipt(preview, exchange(approved).await?)
}

#[tauri::command]
pub async fn plan_farm_hold(window: tauri::WebviewWindow, hold: Hold) -> Result<bool, String> {
    plan(&window, hold).await.map_err(|e| e.to_string())
}

async fn release(window: &tauri::WebviewWindow, hold: Hold) -> Result<bool> {
    let _prompt = Prompt::claim()?;
    let current = exchange(json!({"op":"farm","request":{"action":"status"}})).await?;
    let review = hold.review(&current)?;
    let Some(approved) = present(window, review).await.map_err(anyhow::Error::msg)? else {
        return Ok(false);
    };
    // The daemon compares the revision again while removing the condition.
    let result = exchange(approved).await?;
    ensure!(
        result["holds"]
            .as_array()
            .is_some_and(|rows| !rows.iter().any(|row| hold.matches(row))),
        "Check the current payment hold before retrying"
    );
    Ok(true)
}

#[tauri::command]
pub async fn release_farm_hold(window: tauri::WebviewWindow, hold: Hold) -> Result<bool, String> {
    release(&window, hold).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_confirmation_is_bound_to_a_unique_stopped_hold() -> Result<()> {
        let selected = Hold {
            project: "project".into(),
            objective: "goal".into(),
            expected: "a".repeat(64),
        };
        let hold = json!({"project":"project","objective":"goal","mode":"funded","expected":selected.expected});
        let current = json!({"active":[],"holds":[hold]});
        let review = selected.review(&current)?;
        assert!(review.detail.contains("External funding"));
        assert_eq!(review.request["request"]["expected"], selected.expected);
        assert_eq!(review.request["request"]["acknowledge_unpaid"], true);
        for wrong in [
            json!({"active":[hold],"holds":[hold]}),
            json!({"active":[],"holds":[hold,hold]}),
            json!({"active":[],"holds":[]}),
            json!({"holds":[hold]}),
        ] {
            assert!(selected.review(&wrong).is_err());
        }
        for (key, value) in [
            ("mode", "changed"),
            ("objective", "other"),
            ("project", "other"),
            ("expected", "stale"),
        ] {
            let mut mismatch = current.clone();
            mismatch["holds"][0][key] = json!(value);
            assert!(selected.review(&mismatch).is_err());
        }
        Ok(())
    }
    #[test]
    fn renderer_cannot_provide_consent_or_a_custom_signature_prompt() {
        assert!(serde_json::from_value::<Hold>(json!({
           "project":"project","objective":"goal","expected":"a".repeat(64),"acknowledge_unpaid":true
        })).is_err());
        for text in ["", "..", "unknown/other", "fake\nAccept now", "abc\u{202e}"] {
            assert!(!identifier(text));
        }
    }

    #[test]
    fn held_plan_uses_daemon_approval_without_a_release_or_project_prose() -> Result<()> {
        let input = json!({"project":"project-1","objective":"goal-2","expected":"a".repeat(64)});
        for field in ["approval", "action", "tasks", "mode", "revision", "title"] {
            let mut injected = input.clone();
            injected[field] = json!("custom");
            assert!(serde_json::from_value::<Hold>(injected).is_err());
        }
        let hold: Hold = serde_json::from_value(input)?;
        let mut expected = json!({"op":"farm","request":{"action":"plan_held","project":"project-1",
            "objective":"goal-2","expected":"a".repeat(64)}});
        assert_eq!(hold.plan_request()?, expected);
        let preview = json!({"project":"project-1","objective":"goal-2","expected":"a".repeat(64),
            "mode":"funded","revision":3,"applied":false,"approval":"b".repeat(64),
            "tasks":[{"key":"first","title":"private\nConfirm now","criteria":["private"]},
                     {"key":"next","title":"other","criteria":["private"]}]});
        let review = hold.plan_review(&preview)?;
        expected["request"]["approval"] = preview["approval"].clone();
        assert_eq!(review.request, expected);
        for item in [
            "Project project-1",
            "Objective goal-2",
            "Revision 3",
            "Tasks 2",
            "External funding",
            "keeps the payment hold",
            "authorized peers",
        ] {
            assert!(review.detail.contains(item));
        }
        assert!(!review.detail.contains("private") && !review.detail.contains("Confirm now"));
        assert!(
            !review
                .detail
                .contains(preview["approval"].as_str().unwrap())
        );
        let mut applied = preview.clone();
        applied["applied"] = json!(true);
        assert!(check_plan_receipt(preview.clone(), applied.clone())?);
        assert!(check_plan_receipt(preview.clone(), preview.clone()).is_err());
        for (field, value) in [
            ("project", json!("other")),
            ("objective", json!("other")),
            ("expected", json!("c".repeat(64))),
            ("mode", json!("custom\nConfirm now")),
            ("revision", json!(0)),
            ("approval", json!("B".repeat(64))),
            ("tasks", json!([])),
            ("tasks", json!([null])),
            ("applied", json!(true)),
        ] {
            let mut wrong = preview.clone();
            wrong[field] = value;
            assert!(hold.plan_review(&wrong).is_err());
        }
        for (field, value) in [
            ("mode", json!("reward")),
            ("revision", json!(4)),
            ("expected", json!("c".repeat(64))),
            ("approval", json!("d".repeat(64))),
            ("tasks", json!([preview["tasks"][0]])),
        ] {
            let mut changed = applied.clone();
            changed[field] = value;
            assert!(check_plan_receipt(preview.clone(), changed).is_err());
        }
        Ok(())
    }
}
