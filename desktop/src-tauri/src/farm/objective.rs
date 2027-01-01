//! The owner reviews both sharing the objective and withholding local work.
//! The renderer can request this restriction, never supply its approval.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewObjective {
    project: String,
    expected: String,
    title: String,
    priority: String,
    mode: String,
    from_baseline: Option<Value>,
    goal: Option<Value>,
}

impl NewObjective {
    fn request(&self) -> Result<Value> {
        ensure!(
            identifier(&self.project)
                && hold_digest(&self.expected)
                && !self.title.trim().is_empty()
                && self.title.len() <= 16_384
                && matches!(self.mode.as_str(), "reward" | "funded"),
            "Choose a current project, objective and payment condition"
        );
        Ok(json!({"op":"farm","request":{"action":"create_held",
            "draft":{"project":self.project,"title":self.title,"priority":self.priority,
                "mode":self.mode,"from_baseline":self.from_baseline,"goal":self.goal}}}))
    }

    fn review(&self, preview: &Value) -> Result<Review> {
        let mut request = self.request()?;
        ensure!(
            preview["project"] == self.project
                && preview["project_spec"] == self.expected
                && preview["mode"] == self.mode
                && preview["draft"] == request["request"]["draft"]
                && preview["objective"].is_null()
                && preview["applied"] == false
                && preview["approval"].as_str().is_some_and(hold_digest),
            "The objective or project changed. Review it again"
        );
        let device = preview["device"]
            .as_str()
            .filter(|d| hold_digest(d))
            .context("Unknown device")?;
        let terms = payment_terms(preview)?;
        request["request"]["approval"] = preview["approval"].clone();
        Ok(Review {
            title: "Share this objective with a local hold?".into(),
            detail: format!(
                "Project {}\nThis device {device}\n{terms}\n\nProject members will see the objective. Only this computer will wait for a matching paid permit before running a provider. Other devices and independent checks keep their permissions. The hold survives restarts and revisions. It grants no spending authority and guarantees no payment.",
                self.project
            ),
            button: "Submit and hold locally",
            request,
        })
    }
}

fn verify(mut preview: Value, applied: Value) -> Result<bool> {
    preview["applied"] = json!(true);
    preview["objective"] = applied["objective"].clone();
    ensure!(
        applied["objective"].as_str().is_some_and(identifier) && applied == preview,
        "Could not confirm submission. Check the board and local holds before retrying"
    );
    Ok(true)
}

async fn submit(window: &tauri::WebviewWindow, selection: NewObjective) -> Result<bool> {
    let _prompt = Prompt::claim()?;
    let preview = exchange(selection.request()?).await?;
    let review = selection.review(&preview)?;
    let Some(approved) = present(window, review).await.map_err(anyhow::Error::msg)? else {
        return Ok(false);
    };
    verify(preview, exchange(approved).await?)
}

#[tauri::command]
pub async fn create_held_objective(
    window: tauri::WebviewWindow,
    selection: NewObjective,
) -> Result<bool, String> {
    submit(&window, selection).await.map_err(|e| e.to_string())
}

#[test]
fn only_the_reviewed_draft_can_place_a_new_hold() -> Result<()> {
    let input = json!({"project":"sample","title":"Improve the editor","priority":"directed",
        "mode":"reward","expected":"a".repeat(64)});
    let chosen: NewObjective = serde_json::from_value(input.clone())?;
    let request = chosen.request()?;
    assert_eq!(request["request"]["action"], "create_held");
    assert!(request["request"].get("approval").is_none());
    let response = json!({"project":"sample","draft":request["request"]["draft"],
        "device":"b".repeat(64),"project_spec":input["expected"],"mode":"reward",
        "approval":"c".repeat(64),"objective":null,"applied":false});
    let review = chosen.review(&response)?;
    assert_eq!(review.request["request"]["approval"], response["approval"]);
    assert!(review.detail.contains("KITH reward eligibility"));
    for key in ["approval", "action", "objective", "device"] {
        let mut invalid = input.clone();
        invalid[key] = json!("untrusted");
        assert!(serde_json::from_value::<NewObjective>(invalid).is_err());
    }
    for field in ["title", "priority", "goal", "mode", "from_baseline"] {
        let mut changed = response.clone();
        changed["draft"][field] = json!("changed");
        assert!(chosen.review(&changed).is_err());
    }
    let mut applied = response.clone();
    applied["applied"] = json!(true);
    assert!(verify(response.clone(), applied.clone()).is_err());
    applied["objective"] = json!("assigned");
    assert!(verify(response.clone(), applied.clone())?);
    applied["mode"] = json!("funded");
    assert!(verify(response, applied).is_err());
    Ok(())
}
