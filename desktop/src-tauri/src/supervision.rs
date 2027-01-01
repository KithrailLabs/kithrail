//! Local owner decisions go through a native dialog. The renderer chooses a
//! member and a fixed action. It cannot provide a confirmation, supply an
//! endpoint or receive the signed approval to use outside this operation.
use crate::consent::{Prompt, Review, present};
use anyhow::{Context, Result, bail, ensure};
use kithrail_protocol::{home, rpc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    List {},
    Grant {
        project: String,
        controller: String,
        minutes: u16,
        allow_stop: bool,
    },
    Revoke {
        project: String,
        controller: String,
        expected: String,
    },
    Inspect {
        project: String,
        device: String,
    },
    Stop {
        project: String,
        device: String,
    },
}

fn hash(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn project_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl Action {
    fn request(&self) -> Result<Value> {
        let ok = match self {
            Self::List {} => true,
            Self::Grant {
                project,
                controller,
                minutes,
                ..
            } => project_id(project) && hash(controller) && (1..=10_080).contains(minutes),
            Self::Revoke {
                project,
                controller,
                expected,
            } => project_id(project) && hash(controller) && hash(expected),
            Self::Inspect { project, device } | Self::Stop { project, device } => {
                project_id(project) && hash(device)
            }
        };
        ensure!(ok, "Choose a current device, project and valid duration");
        Ok(json!({"op":"supervise","request":self}))
    }
}

fn token(preview: &Value, now: u64, max: u64) -> Result<&str> {
    let end = preview["approve_before"]
        .as_u64()
        .context("Missing confirmation deadline")?;
    ensure!(
        now < end && end <= now.saturating_add(max),
        "Review the action again"
    );
    preview["approval"]
        .as_str()
        .filter(|s| hash(s))
        .context("Missing confirmation")
}

fn review(action: &Action, list: &Value, preview: &Value, now: u64) -> Result<Review> {
    let local = list["device"]
        .as_str()
        .filter(|s| hash(s))
        .context("Check the local device")?;
    let mut request = action.request()?;
    let (title, detail, button) = match action {
        Action::Grant {
            project,
            controller,
            minutes,
            allow_stop,
        } => {
            ensure!(
                local != controller
                    && preview["target"] == local
                    && preview["project"] == *project
                    && preview["controller"] == *controller
                    && preview["minutes"] == *minutes
                    && preview["allow_stop"] == *allow_stop
                    && preview["policy"].as_str().is_some_and(hash),
                "This delegation no longer matches the local device"
            );
            request["request"]["approve"] = json!(token(preview, now, 300)?);
            let effect = if *allow_stop {
                "It can also stop all work on this computer, including other projects, farming and active setup. Only the local owner can resume."
            } else {
                "It cannot stop work or change this device."
            };
            (
                "Delegate access to this computer?",
                format!(
                    "For {minutes} minutes, the controller can check capacity and the number of running jobs for this project. {effect}\n\nProject {project}\nController {controller}\nThis computer {local}\n\nThis replaces any previous grant for this controller and project."
                ),
                if *allow_stop {
                    "Allow status and stop"
                } else {
                    "Allow status only"
                },
            )
        }
        Action::Revoke {
            project,
            controller,
            expected,
        } => {
            ensure!(
                list["grants"].as_array().is_some_and(|a| a
                    .iter()
                    .any(|g| g["project"] == *project
                        && g["controller"] == *controller
                        && g["id"] == *expected)),
                "Refresh local grants first"
            );
            (
                "Revoke this controller’s access?",
                format!(
                    "This controller will lose supervision through this project immediately. Existing project membership stays in place.\n\nProject {project}\nController {controller}\nThis computer {local}"
                ),
                "Revoke supervision",
            )
        }
        Action::Stop { project, device } => {
            let r = &preview["receipt"]["value"];
            let status = &r["status"];
            ensure!(
                local != device
                    && r["version"] == 1
                    && r["controller"] == local
                    && r["target"] == *device
                    && r["project"] == *project
                    && r["issued_at"]
                        .as_u64()
                        .is_some_and(|t| t.abs_diff(now) <= 30)
                    && status["can_stop"] == true,
                "Check the remote device again"
            );
            let approval = token(status, now, 90)?;
            let until = status["approve_before"]
                .as_u64()
                .context("Missing deadline")?;
            ensure!(
                status["expires_at"]
                    .as_u64()
                    .is_some_and(|end| until <= end),
                "The remote grant is expiring"
            );
            request["request"]["approve"] = json!(approval);
            (
                "Stop all work on that computer?",
                format!(
                    "This interrupts every project, active setup and farming on the selected computer. It disables new work until the device owner resumes locally. Other devices keep working.\n\nRemote computer {device}\nProject {project}\nThis controller {local}"
                ),
                "Stop remote work",
            )
        }
        _ => bail!("This operation needs no confirmation"),
    };
    Ok(Review {
        title: title.into(),
        detail,
        button,
        request,
    })
}

fn redacted_status(value: &Value) -> Result<Value> {
    let r = &value["receipt"]["value"];
    let s = &r["status"];
    ensure!(
        s["approval"].is_null()
            && s["approve_before"].is_null()
            && matches!(
                s["capacity"].as_str(),
                Some(
                    "disabled"
                        | "draining"
                        | "paused"
                        | "unassigned"
                        | "waiting"
                        | "busy"
                        | "available"
                )
            )
            && s["project_jobs"].is_u64()
            && s["can_stop"].is_boolean()
            && r["issued_at"].is_u64()
            && s["expires_at"].is_u64(),
        "Check the remote device again"
    );
    Ok(
        json!({"device":r["target"],"project":r["project"],"issued_at":r["issued_at"],
        "capacity":s["capacity"],"project_jobs":s["project_jobs"],
        "can_stop":s["can_stop"],"expires_at":s["expires_at"]}),
    )
}

async fn exchange(request: Value) -> Result<Value> {
    tokio::task::spawn_blocking(move || rpc(&home(), &request)).await?
}

async fn execute(window: &tauri::WebviewWindow, action: Action) -> Result<Option<Value>> {
    let request = action.request()?;
    match action {
        Action::List {} => return Ok(Some(exchange(request).await?)),
        Action::Inspect { .. } => return Ok(Some(redacted_status(&exchange(request).await?)?)),
        _ => {}
    }
    let _prompt = Prompt::claim()?;
    let list = exchange(Action::List {}.request()?).await?;
    let preview = if matches!(action, Action::Revoke { .. }) {
        Value::Null
    } else {
        exchange(request).await?
    };
    let prompt = review(
        &action,
        &list,
        &preview,
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
    )?;
    let Some(approved) = present(window, prompt).await.map_err(anyhow::Error::msg)? else {
        return Ok(None);
    };
    let result = exchange(approved).await?;
    let answer = match action {
        Action::Stop { .. } => redacted_status(&result)?,
        Action::Revoke { .. } if result["revoked"] == true => json!({"revoked":true}),
        Action::Grant { .. } if result["grant"]["id"].as_str().is_some_and(hash) => {
            json!({"granted":true})
        }
        _ => bail!("Refresh local grants and check the remote device before retrying"),
    };
    Ok(Some(answer))
}

#[tauri::command]
pub async fn supervise_device(
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<Option<Value>, String> {
    execute(&window, action).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_native_scope_includes_the_exact_grant_and_expiry() {
        let me = "1".repeat(64);
        let other = "2".repeat(64);
        let target = json!({"device":me,"grants":[]});
        let grant = Action::Grant {
            project: "home".into(),
            controller: other.clone(),
            minutes: 30,
            allow_stop: false,
        };
        let mut preview = json!({"target":me,"project":"home","controller":other,"minutes":30,
            "allow_stop":false,"policy":"3".repeat(64),"approve_before":200,"approval":"4".repeat(64)});
        let native = review(&grant, &target, &preview, 100).unwrap();
        assert!(native.detail.contains("cannot stop"));
        assert_eq!(native.request["request"]["approve"], preview["approval"]);
        assert!(review(&grant, &target, &preview, 200).is_err());
        preview["allow_stop"] = json!(true);
        assert!(review(&grant, &target, &preview, 100).is_err());
        preview["allow_stop"] = json!(false);
        preview["target"] = json!(other);
        assert!(review(&grant, &target, &preview, 100).is_err());
        let revoke = Action::Revoke {
            project: "home".into(),
            controller: "2".repeat(64),
            expected: "5".repeat(64),
        };
        assert!(review(&revoke, &target, &Value::Null, 100).is_err());
        let list = json!({"device":me,"grants":[{"controller":other,"project":"home","id":"5".repeat(64)}]});
        assert!(review(&revoke, &list, &Value::Null, 100).is_ok());
    }

    #[test]
    fn a_stop_is_bound_to_the_signed_remote_receipt_and_never_exposed_to_the_renderer() {
        let local = "5".repeat(64);
        let device = "6".repeat(64);
        let list = json!({"device":local});
        let stop = Action::Stop {
            project: "home".into(),
            device: device.clone(),
        };
        let mut preview = json!({"receipt":{"value":{"version":1,"issued_at":100,"project":"home",
            "controller":local,"target":device,"status":{"capacity":"busy","can_stop":true,
            "project_jobs":2,"expires_at":600,"approval":"7".repeat(64),"approve_before":160}}}});
        assert!(
            review(&stop, &list, &preview, 100)
                .unwrap()
                .detail
                .contains("every project")
        );
        assert!(redacted_status(&preview).is_err());
        assert!(review(&stop, &list, &preview, 160).is_err());
        preview["receipt"]["value"]["target"] = json!("8".repeat(64));
        assert!(review(&stop, &list, &preview, 100).is_err());
        let s = &mut preview["receipt"]["value"]["status"];
        s["approval"] = Value::Null;
        s["approve_before"] = Value::Null;
        s["untrusted"] = json!("extra data");
        let result = redacted_status(&preview).unwrap();
        assert!(result.get("untrusted").is_none() && result.get("approval").is_none());
    }

    #[test]
    fn no_additional_intents_or_arguments_from_the_webview() {
        for request in [
            json!({"action":"start"}),
            json!({"action":"list","wallet":true}),
            json!({"action":"stop","project":"home","device":"4".repeat(64),"approve":"0".repeat(64)}),
            json!({"action":"grant","project":"home","controller":"2".repeat(64),"minutes":1,"allow_stop":true,"endpoint":"local"}),
        ] {
            assert!(serde_json::from_value::<Action>(request).is_err());
        }
        assert!(
            Action::Inspect {
                project: "bad\nproject".into(),
                device: "1".repeat(64)
            }
            .request()
            .is_err()
        );
    }
}
