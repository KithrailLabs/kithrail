//! Reinspect the selected feed through Core. The renderer can identify a
//! prior preview but cannot supply the approved RPC or the prompt text.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldIssues {
    project: String,
    expected: String,
    spec: String,
    revision: Option<String>,
    device: String,
    repository: String,
    selection: String,
    limit: u8,
    follow_ups: bool,
    issue_hold: String,
}

impl HeldIssues {
    fn inspect(&self) -> Result<Value> {
        ensure!(
            identifier(&self.project)
                && identifier(&self.repository)
                && hold_digest(&self.expected)
                && hold_digest(&self.spec)
                && hold_digest(&self.device)
                && self.revision.as_deref().is_none_or(hold_digest)
                && matches!(
                    self.selection.as_str(),
                    "labelled" | "collaborators" | "open"
                )
                && (1..=8).contains(&self.limit)
                && matches!(self.issue_hold.as_str(), "reward" | "funded"),
            "Review the repository and issue payment terms again"
        );
        Ok(
            json!({"op":"inspect_intake","project":self.project,"request":{
            "repository":self.repository,"selection":self.selection,"limit":self.limit,
            "follow_ups":self.follow_ups,"issue_hold":self.issue_hold}}),
        )
    }

    fn review(&self, preview: &Value) -> Result<Review> {
        let mut request = self.inspect()?;
        let scope = &preview["scope"];
        let issues = &scope["issues"];
        ensure!(
            preview["approval"] == self.expected
                && preview["project"] == self.project
                && preview["device"] == self.device
                && preview["spec"] == self.spec
                && preview.get("revision") == Some(&json!(self.revision))
                && preview["issue_hold"] == self.issue_hold
                && issues["selection"] == self.selection
                && scope["limit"] == self.limit
                && scope["follow_ups"] == self.follow_ups,
            "The project, issue source or payment terms changed. Preview sources again"
        );
        let remote = issues["remote"]
            .as_str()
            .filter(|s| {
                s.split_once('/')
                    .is_some_and(|(a, b)| identifier(a) && identifier(b))
            })
            .context("Unexpected GitHub repository")?;
        let repo_id = issues["repository_id"]
            .as_str()
            .filter(|s| {
                s.parse::<u64>()
                    .is_ok_and(|id| id > 0 && id.to_string() == *s)
            })
            .context("Unexpected GitHub repository ID")?;
        let selection = match self.selection.as_str() {
            "labelled" => "Only issues labelled kithrail",
            "collaborators" => "Owners, members and collaborators",
            _ => "All eligible public issues, including submissions from strangers",
        };
        let terms = payment_terms(&json!({"mode":self.issue_hold}))?;
        let follow = if self.follow_ups {
            "Review follow-ups use ordinary permissions."
        } else {
            "Review follow-ups are off."
        };
        request["op"] = json!("enable_intake");
        request["approval"] = preview["approval"].clone();
        Ok(Review {
            title: "Enable new issues with a local payment hold?".into(),
            detail: format!(
                "{remote} · GitHub ID {repo_id}\n{selection}\nUp to {} open requests per source\nProject {}\nPublisher {}\n\n{terms} · Only this publisher waits for a matching permit before running a provider on each new issue. Other authorized devices can start work. {follow} Existing work keeps its terms. No new spending is allowed and payment is not guaranteed.",
                self.limit, self.project, self.device
            ),
            button: "Enable and hold locally",
            request,
        })
    }

    fn verify(&self, preview: &Value, result: &Value) -> Result<bool> {
        ensure!(
            result["active"] == true
                && result["publisher"] == true
                && result["revision"].as_str().is_some_and(hold_digest)
                && result["revision"] != preview["revision"]
                && result["cursor"]["issue_hold"] == self.issue_hold
                && result["settings"] == preview["scope"],
            "Check Continuous work and the publisher’s local holds before retrying"
        );
        Ok(true)
    }
}

async fn submit(window: &tauri::WebviewWindow, selection: HeldIssues) -> Result<bool> {
    let _prompt = Prompt::claim()?;
    let preview = exchange(selection.inspect()?).await?;
    let review = selection.review(&preview)?;
    let Some(approved) = present(window, review).await.map_err(anyhow::Error::msg)? else {
        return Ok(false);
    };
    selection.verify(&preview, &exchange(approved).await?)
}

#[tauri::command]
pub async fn enable_held_issues(
    window: tauri::WebviewWindow,
    selection: HeldIssues,
) -> Result<bool, String> {
    submit(&window, selection).await.map_err(|e| e.to_string())
}

#[test]
fn confirmed_source_needs_matching_device_terms_scope_and_receipt() -> Result<()> {
    let input = json!({"project":"demo","spec":"a".repeat(64),"expected":"b".repeat(64),
        "device":"c".repeat(64),"revision":null,"selection":"labelled","repository":"repo",
        "limit":2,"follow_ups":true,"issue_hold":"reward"});
    let feed: HeldIssues = serde_json::from_value(input.clone())?;
    assert!(feed.inspect()?.get("approval").is_none());
    let preview = json!({"approval":input["expected"],"spec":input["spec"],"project":"demo",
        "device":input["device"],"revision":null,"issue_hold":"reward",
        "scope":{"limit":2,"follow_ups":true,"issues":{"remote":"fixture/demo","repository_id":"402","selection":"labelled"}},
        "eligible":[{"title":"Untrusted report"}]});
    let review = feed.review(&preview)?;
    assert_eq!(review.request["op"], "enable_intake");
    assert_eq!(review.request["approval"], input["expected"]);
    assert_eq!(review.request["request"]["issue_hold"], "reward");
    assert!(review.detail.contains("fixture/demo") && !review.detail.contains("Untrusted report"));
    for key in ["approval", "request", "op"] {
        let mut forged = input.clone();
        forged[key] = json!("supplied");
        assert!(serde_json::from_value::<HeldIssues>(forged).is_err());
    }
    for path in [
        "/revision",
        "/device",
        "/approval",
        "/issue_hold",
        "/spec",
        "/project",
        "/scope/issues/selection",
        "/scope/limit",
        "/scope/follow_ups",
        "/scope/issues/remote",
        "/scope/issues/repository_id",
    ] {
        let mut stale = preview.clone();
        *stale.pointer_mut(path).unwrap() = json!("changed");
        assert!(feed.review(&stale).is_err());
    }
    let mut result = json!({"active":true,"publisher":true,"revision":"d".repeat(64),
        "settings":preview["scope"],"cursor":{"issue_hold":"reward"}});
    assert!(feed.verify(&preview, &result)?);
    result["cursor"] = Value::Null;
    assert!(feed.verify(&preview, &result).is_err());
    Ok(())
}
