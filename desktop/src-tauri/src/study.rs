//! Native-only private file selection and confirmation. The renderer sees
//! status and commitments. It cannot supply a file, a pin, signed contents,
//! an approval code or a replacement request at confirmation time.
use crate::{
    client_command,
    consent::{Prompt, Review, present},
};
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Status {
        project: String,
    },
    Authorize {
        project: String,
        objective: String,
        mode: String,
    },
    Cancel {
        project: String,
        challenge: String,
    },
    Export {
        project: String,
        challenge: String,
        acknowledge_private: bool,
    },
}

fn name(label: &str) -> bool {
    (1..=64).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .filter(|s| {
            (1..=256).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-/+".contains(&b))
        })
        .context("Invalid study field")
}

fn review(preview: &Value, project: &str, objective: &str, mode: &str, now: u64) -> Result<Review> {
    ensure!(
        name(project)
            && name(objective)
            && matches!(mode, "reward" | "volunteer")
            && preview["project"] == project
            && preview["objective"] == objective
            && preview["mode"] == mode
            && preview["payment_authorized"] == false,
        "Review the project and participation mode again"
    );
    let request = &preview["request"];
    let pin = &preview["pin"];
    let challenge = field(request, "challenge")?;
    let skill = field(&request["key"], "skill")?;
    let weights = field(pin, "sha256")?;
    let license = field(pin, "license")?;
    let repo = field(pin, "repository")?;
    let file = field(pin, "file")?;
    let bytes = pin["bytes"].as_u64().context("Missing model size")?;
    let max = preview["max_download"]
        .as_u64()
        .context("Missing transfer allowance")?;
    let approval = field(preview, "approval")?;
    let fingerprint = field(preview, "fingerprint")?;
    let terms = request["licenses"]
        .as_array()
        .context("Missing license chain")?;
    let expires = request["expires_at"].as_u64().context("Missing expiry")?;
    let until = preview["approve_before"]
        .as_u64()
        .context("Missing deadline")?;
    let operators = preview["brief"]["operators"]
        .as_object()
        .context("Missing operators")?;
    ensure!(
        request["version"] == 1
            && hash(challenge)
            && hash(approval)
            && hash(fingerprint)
            && hash(weights)
            && request["key"]["weights"] == weights
            && request["key"]["manifest"] == pin["manifest_sha256"]
            && hash(field(pin, "manifest_sha256")?)
            && matches!(
                skill,
                "implement" | "plan" | "review" | "classify" | "assist" | "geometry"
            )
            && (4..=128).contains(&operators.len())
            && (1..=16).contains(&terms.len())
            && terms.iter().all(|t| t == license)
            && (1_048_576..=17_179_869_184).contains(&bytes)
            && (max == 0 || max == bytes)
            && now < until
            && until <= now.saturating_add(600)
            && until <= expires
            && expires <= now.saturating_add(3600),
        "The request, deadline, license or authorized target changed"
    );
    let participation = if mode == "volunteer" {
        "Volunteer without KITH"
    } else {
        "Use this device’s current private test registration"
    };
    let transfer = if max == 0 {
        "Use cached weights only".to_string()
    } else {
        format!("Reserve up to {max} bytes of the model download budget")
    };
    let detail = format!(
        "{participation}. {transfer}.\n\nProject {project}\nObjective {objective}\n\
        Model {repo}/{file}\n{license} across {} license records\n\
        SHA-256 {weights}\n\nTest six synthetic {skill} cases on this CPU within {} seconds. \
        Share conditions, timing and failures with the project. This cannot retain new weights, \
        enroll a model or transfer funds. Private export requires a separate action.\n\n\
        Request {challenge}\nReview fingerprint {fingerprint}",
        terms.len(),
        expires - now
    );
    Ok(Review {
        title: "Approve one local model study?".into(),
        detail,
        button: "Approve this comparison",
        request: json!({"op":"benchmark","request":{"action":"authorize","project":project,
            "objective":objective,"mode":mode,"request":request,"pin":pin,"approve":approval}}),
    })
}

fn client() -> Result<Command> {
    let mut cmd = client_command()?;
    cmd.stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .arg("--home")
        .arg(home())
        .args(["contribution", "benchmark"]);
    Ok(cmd)
}

fn preview(
    project: &str,
    objective: &str,
    mode: &str,
    request: &Path,
    pin: &Path,
) -> Result<Review> {
    ensure!(
        name(project)
            && name(objective)
            && matches!(mode, "volunteer" | "reward")
            && request.is_absolute()
            && pin.is_absolute()
            && pin != request,
        "Choose one objective, participation mode and two different private files"
    );
    let output = client()?
        .arg("authorize")
        .arg(format!("--project={project}"))
        .arg(format!("--objective={objective}"))
        .arg(format!("--mode={mode}"))
        .arg("--request")
        .arg(request)
        .arg("--pin")
        .arg(pin)
        .stdout(Stdio::piped())
        .output()?;
    ensure!(
        output.status.success() && output.stdout.len() <= 128 * 1024,
        "Check the request and citation, permissions, available budget and current device registration"
    );
    review(
        &serde_json::from_slice(&output.stdout)?,
        project,
        objective,
        mode,
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
    )
}

async fn choose(window: &tauri::WebviewWindow, title: &str) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_parent(window)
        .set_title(title)
        .add_filter("Private JSON", &["json"])
        .pick_file()
        .await
        .map(|p| p.path().to_path_buf())
}

async fn exchange(request: Value) -> Result<Option<Value>, String> {
    tokio::task::spawn_blocking(move || rpc(&home(), &request).map(Some).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn model_study(
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<Option<Value>, String> {
    match action {
        Action::Authorize{project,objective,mode} => {
            let _prompt = Prompt::claim().map_err(|e|e.to_string())?;
            let Some(request) = choose(&window,"Choose the authorized model study request").await else {return Ok(None)};
            let Some(pin) = choose(&window,"Choose the exact model citation for this study").await else {return Ok(None)};
            let prompt = tokio::task::spawn_blocking(move||preview(&project,&objective,&mode,&request,&pin))
                .await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?;
            let Some(approved) = present(&window,prompt).await? else {return Ok(None)};
            exchange(approved).await
        }
        Action::Status{project} if name(&project) => {
            exchange(json!({"op":"benchmark","request":{"action":"status","project":project}})).await
        }
        Action::Cancel{project,challenge} if name(&project) && hash(&challenge) => {
            exchange(json!({"op":"benchmark","request":{"action":"cancel","project":project,"challenge":challenge}})).await
        }
        Action::Export{project,challenge,acknowledge_private:true} if name(&project) && hash(&challenge) => {
            let _prompt = Prompt::claim().map_err(|e|e.to_string())?;
            let Some(file) = rfd::AsyncFileDialog::new().set_parent(&window)
                .set_title("Save the signed comparison and private operator roster")
                .set_file_name("Kithrail private study.json").add_filter("Private JSON",&["json"])
                .save_file().await else {return Ok(None)};
            let path = file.path().to_path_buf();
            let saved = tokio::task::spawn_blocking(move || -> Result<bool> {
                Ok(client()?.arg("export").arg(format!("--project={project}"))
                    .arg(format!("--challenge={challenge}")).arg("--acknowledge-private")
                    .arg("--output").arg(path).status()?.success())
            }).await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?;
            if saved {Ok(Some(json!({"saved":true})))} else {
                Err("Recheck report validity and choose a new private file.".to_owned())
            }
        }
        _ => Err("Select this project’s study and acknowledge the private information first.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({
            "project":"project","objective":"evaluation","mode":"volunteer","payment_authorized":false,
            "max_download":4_194_304,"approval":"9".repeat(64),"fingerprint":"a".repeat(64),
            "approve_before":110,"brief":{"operators":{"a":"1","b":"2","c":"3","d":"4"}},
            "request":{"version":1,"challenge":"e".repeat(64),"expires_at":990,"licenses":["MIT","MIT"],
                "key":{"skill":"review","weights":"b".repeat(64),"manifest":"c".repeat(64)}},
            "pin":{"sha256":"b".repeat(64),"manifest_sha256":"c".repeat(64),"license":"MIT",
                "repository":"Qwen/Example","file":"example.gguf","bytes":4194304}
        })
    }

    #[test]
    fn approval_is_bound_to_the_exact_native_preview() -> Result<()> {
        let v = sample();
        let check = |p: &Value| review(p, "project", "evaluation", "volunteer", 100);
        let r = check(&v)?;
        assert!(r.detail.contains("4194304 bytes"));
        assert!(r.detail.contains("Volunteer without KITH"));
        assert!(!r.detail.contains(&"9".repeat(64)));
        assert_eq!(r.request["request"]["approve"], v["approval"]);
        assert!(review(&v, "project", "evaluation", "reward", 100).is_err());
        assert!(review(&v, "project", "evaluation", "volunteer", 110).is_err());
        for pointer in [
            "/request/key/weights",
            "/request/licenses/1",
            "/pin/file",
            "/project",
            "/max_download",
        ] {
            let mut bad = v.clone();
            *bad.pointer_mut(pointer).unwrap() = json!("changed\ntext");
            assert!(check(&bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn renderer_cannot_supply_a_file_or_approve_itself() {
        let mut action =
            json!({"action":"authorize","project":"p","objective":"o","mode":"volunteer"});
        assert!(serde_json::from_value::<Action>(action.clone()).is_ok());
        for key in ["file", "pin", "request", "approve", "activation"] {
            action[key] = json!("injected");
            assert!(serde_json::from_value::<Action>(action.clone()).is_err());
            action.as_object_mut().unwrap().remove(key);
        }
    }
}
