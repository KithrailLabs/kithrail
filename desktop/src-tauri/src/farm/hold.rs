//! The renderer selects the objective and payment mode. Only the native
//! dialog can return the daemon's private, one-use approval.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    project: String,
    objective: String,
    revision: u32,
    mode: String,
    expected: String,
}

impl Selection {
    fn request(&self) -> Result<Value> {
        ensure!(
            identifier(&self.project)
                && identifier(&self.objective)
                && self.revision > 0
                && matches!(self.mode.as_str(), "reward" | "funded")
                && hold_digest(&self.expected),
            "Choose the current objective and payment terms"
        );
        Ok(
            json!({"op":"farm","request":{"action":"hold","project":self.project,
            "objective":self.objective,"revision":self.revision,"mode":self.mode}}),
        )
    }

    fn review(&self, preview: &Value) -> Result<Review> {
        let mut request = self.request()?;
        ensure!(
            preview["project"] == self.project
                && preview["objective"] == self.objective
                && preview["revision"] == self.revision
                && preview["mode"] == self.mode
                && preview["project_spec"] == self.expected
                && preview["applied"] == false
                && preview["approval"].as_str().is_some_and(hold_digest),
            "The objective or its terms changed. Review the latest version"
        );
        let device = preview["device"]
            .as_str()
            .filter(|d| hold_digest(d))
            .context("Unknown device")?;
        let terms = payment_terms(preview)?;
        request["request"]["approval"] = preview["approval"].clone();
        Ok(Review {
            title: "Hold this objective for a paid permit?".into(),
            detail: format!(
                "Project {}\nObjective {}\nRevision {} · {terms}\nThis device {device}\n\nOn this computer, provider work must wait for a matching local permit. This condition survives restart and objective changes until you explicitly allow unpaid work. Other devices and independent checks keep their permissions. This grants no work or spending authority and guarantees no payment.",
                self.project, self.objective, self.revision
            ),
            button: "Place local hold",
            request,
        })
    }
}

async fn place(window: &tauri::WebviewWindow, selection: Selection) -> Result<bool> {
    let _prompt = Prompt::claim()?;
    let mut preview = exchange(selection.request()?).await?;
    let review = selection.review(&preview)?;
    let Some(approved) = present(window, review).await.map_err(anyhow::Error::msg)? else {
        return Ok(false);
    };
    preview["applied"] = json!(true);
    ensure!(
        exchange(approved).await? == preview,
        "Check the latest local hold before proceeding"
    );
    Ok(true)
}

#[tauri::command]
pub async fn create_farm_hold(
    window: tauri::WebviewWindow,
    selection: Selection,
) -> Result<bool, String> {
    place(&window, selection).await.map_err(|e| e.to_string())
}

#[test]
fn native_hold_confirms_only_the_selected_objective_revision_and_terms() -> Result<()> {
    let input = json!({"project":"demo","objective":"goal","revision":2,"mode":"funded",
        "expected":"a".repeat(64)});
    let selected: Selection = serde_json::from_value(input.clone())?;
    let mut expected = json!({"op":"farm","request":{"action":"hold","project":"demo",
        "objective":"goal","revision":2,"mode":"funded"}});
    assert_eq!(selected.request()?, expected);
    let preview = json!({"project":"demo","objective":"goal","revision":2,"mode":"funded",
        "device":"b".repeat(64),"approval":"c".repeat(64),"applied":false,"project_spec":input["expected"]});
    let review = selected.review(&preview)?;
    expected["request"]["approval"] = preview["approval"].clone();
    assert_eq!(review.request, expected);
    assert!(review.detail.contains("External funding") && review.detail.contains("Revision 2"));
    assert!(
        !review
            .detail
            .contains(preview["approval"].as_str().unwrap())
    );
    for key in ["approval", "title", "action", "device"] {
        let mut forged = input.clone();
        forged[key] = json!("custom");
        assert!(serde_json::from_value::<Selection>(forged).is_err());
    }
    for (key, value) in [
        ("mode", json!("reward")),
        ("revision", json!(1)),
        ("project", json!("other")),
        ("objective", json!("different")),
        ("device", json!("unknown")),
        ("approval", json!("missing")),
        ("project_spec", json!("b".repeat(64))),
        ("applied", json!(true)),
    ] {
        let mut changed = preview.clone();
        changed[key] = value;
        assert!(selected.review(&changed).is_err());
    }
    let mut unpaid = input;
    unpaid["mode"] = json!("volunteer");
    assert!(
        serde_json::from_value::<Selection>(unpaid)?
            .request()
            .is_err()
    );
    Ok(())
}
