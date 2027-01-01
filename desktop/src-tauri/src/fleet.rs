//! Only a display projection crosses to the renderer. The installed client
//! exports requests and reads bounded, sealed approvals via native pickers.
use crate::consent::{Prompt, Review, present};
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    process::Stdio,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    device: String,
    address: String,
    chain_id: u64,
    since: u64,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Status {},
    Prepare {
        owner: Owner,
    },
    Enable {
        owner: Owner,
        expires_at: u64,
    },
    Disable {},
    Block {
        device: String,
        id: String,
        expires_at: u64,
    },
}

fn hex(s: &str, length: usize) -> bool {
    s.len() == length && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn fleet(request: Value) -> Result<Value> {
    rpc(&home(), &json!({"op":"fleet","request":request}))
}

fn status() -> Result<Value> {
    fleet(json!({"action":"status"}))
}

// Do not forward the signed request, unknown fields or raw errors, even if
// the daemon gains a more detailed diagnostic view in the future.
fn display(mut view: Value) -> Result<Value> {
    let pending = view["pending"].is_string();
    ensure!(view["local_id"].as_str().is_some_and(|id| hex(id, 64)));
    ensure!(view["enabled"].is_boolean() && view["direct"].is_boolean());
    let nodes = view["nodes"].as_array_mut().context("Expected devices")?;
    for node in nodes {
        node.as_object_mut()
            .context("Expected a device")?
            .retain(|k, _| {
                matches!(
                    k.as_str(),
                    "id" | "name" | "kind" | "at" | "expires_at" | "agents"
                )
            });
        for agent in node["agents"].as_array_mut().context("Expected agents")? {
            agent
                .as_object_mut()
                .context("Expected an agent")?
                .retain(|k, _| {
                    matches!(
                        k.as_str(),
                        "id" | "name" | "state" | "project" | "updated_at" | "done" | "total"
                    )
                });
            if let Some(project) = agent["project"].as_str() {
                ensure!(
                    project
                        .strip_prefix("Project ")
                        .is_some_and(|id| hex(id, 8))
                );
            }
        }
    }
    Ok(
        json!({"enabled":view["enabled"],"direct":view["direct"],"local_id":view["local_id"],
        "expires_at":view["expires_at"],"pending":pending,"nodes":view["nodes"]}),
    )
}

impl Owner {
    fn check(&self, view: &Value, wallet: &Value, expires: Option<u64>, at: u64) -> Result<()> {
        ensure!(
            view["enabled"] == false
                && hex(&self.device, 64)
                && view["local_id"] == self.device
                && wallet["state"] == "paired"
                && wallet["contract_wallet"] == false
                && wallet["since"] == self.since
                && wallet["chain_id"] == self.chain_id
                && wallet["address"] == self.address
                && self.chain_id >> 24 == 0x4b4954
                && self.chain_id & 0xffffff != 0
                && self
                    .address
                    .strip_prefix("0x")
                    .is_some_and(|s| hex(s, 40) && s.bytes().any(|c| c != b'0'))
        );
        if let Some(end) = expires {
            ensure!(view["pending"].is_string() && view["expires_at"] == end && at < end);
        } else {
            ensure!(view["pending"].is_null() && view["expires_at"].is_null());
        }
        Ok(())
    }

    fn verify(&self, expires: Option<u64>) -> Result<Value> {
        let view = status()?;
        let wallet = rpc(
            &home(),
            &json!({"op":"rewards","request":{"action":"status"}}),
        )?;
        self.check(&view, &wallet, expires, now()?)?;
        Ok(view)
    }
}

fn transfer(path: &Path, owner: &Owner, expires: Option<u64>, expected: &Value) -> Result<Value> {
    ensure!(path.is_absolute() && path.extension().is_some_and(|ext| ext == "json"));
    // Recheck both the pairing and the exact request after native dialogs.
    // The daemon also verifies the receipt against its live pending request.
    ensure!(owner.verify(expires)?["pending"] == *expected);
    let mut cmd = super::client_command()?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .arg("--home")
        .arg(home())
        .arg("fleet");
    if expires.is_some() {
        cmd.arg("enable")
            .arg("--chain-id")
            .arg(owner.chain_id.to_string())
            .arg("--address")
            .arg(&owner.address)
            .arg("--response")
            .arg(path);
    } else {
        cmd.arg("prepare").arg("--output").arg(path);
    }
    ensure!(cmd.status()?.success());
    let view = status()?;
    ensure!(
        view["local_id"] == owner.device
            && view["enabled"] == expires.is_some()
            && view["pending"].is_string() == expires.is_none()
    );
    display(view)
}

async fn confirm(
    window: &tauri::WebviewWindow,
    title: &str,
    detail: String,
    button: &'static str,
) -> Result<bool> {
    Ok(present(
        window,
        Review {
            title: title.into(),
            detail,
            button,
            request: Value::Null,
        },
    )
    .await
    .map_err(anyhow::Error::msg)?
    .is_some())
}

async fn file_action(
    window: &tauri::WebviewWindow,
    owner: Owner,
    expires: Option<u64>,
) -> Result<Option<Value>> {
    let (owner, expected) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut view = owner.verify(expires)?;
        Ok((owner, view["pending"].take()))
    })
    .await??;
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(window)
        .add_filter("Private workforce", &["json"]);
    let file = if expires.is_some() {
        dialog
            .set_title("Choose the sealed workforce approval")
            .pick_file()
            .await
    } else {
        dialog
            .set_title("Save a public device request in a private folder")
            .set_file_name("kithrail-workforce-request.json")
            .save_file()
            .await
    };
    let Some(file) = file else { return Ok(None) };
    let mut path = file.path().to_owned();
    if expires.is_none() && path.extension().is_none() {
        path.set_extension("json");
    }
    if expires.is_some() && !confirm(window,
        "Share workforce reports for up to 30 days?",
        format!("Compare the entire device ID, disposable wallet and chain with the separate signer.\n\nComputer {}\nWallet {}\nPrivate chain {}\n\nWhen direct networking is on, other devices approved by this wallet can see agent names, stages, times, task counts and project aliases on the private IPv4 LAN. Read only. No spending or task control.", owner.device, owner.address, owner.chain_id),
        "Enable sharing").await? {
        return Ok(None);
    }
    tokio::task::spawn_blocking(move || transfer(&path, &owner, expires, &expected).map(Some))
        .await?
}

fn check_peer(view: &Value, device: &str, id: &str, end: u64, at: u64) -> Result<()> {
    ensure!(
        hex(device, 64)
            && hex(id, 64)
            && device != id
            && view["enabled"] == true
            && view["local_id"] == device
            && view["expires_at"] == end
            && at < end
            && view["nodes"]
                .as_array()
                .is_some_and(|nodes| nodes.iter().any(|n| n["id"] == id))
    );
    Ok(())
}

async fn execute(window: &tauri::WebviewWindow, action: Action) -> Result<Option<Value>> {
    if matches!(action, Action::Status {}) {
        return tokio::task::spawn_blocking(|| display(status()?).map(Some)).await?;
    }
    let _prompt = Prompt::claim()?;
    let request = match action {
        Action::Prepare { owner } => return file_action(window, owner, None).await,
        Action::Enable { owner, expires_at } => {
            return file_action(window, owner, Some(expires_at)).await;
        }
        Action::Disable {} => {
            // Even when a report is unreadable, allow the owner to stop sharing.
            if !confirm(window, "Turn off private workforce here?",
                "Cancel pending approval, stop sharing and clear peer reports and local blocks on this computer. Other devices keep their own approvals.".into(),
                "Turn off").await? { return Ok(None); }
            json!({"action":"disable"})
        }
        Action::Block {
            device,
            id,
            expires_at,
        } => {
            check_peer(
                &tokio::task::spawn_blocking(status).await??,
                &device,
                &id,
                expires_at,
                now()?,
            )?;
            if !confirm(window,"Block this device here?",
                format!("Device {id}\n\nForget its reports and stop exchanging new reports with it on this computer until you enroll again. Other devices keep their own settings."),
                "Block here").await? { return Ok(None); }
            check_peer(
                &tokio::task::spawn_blocking(status).await??,
                &device,
                &id,
                expires_at,
                now()?,
            )?;
            json!({"action":"block","id":id})
        }
        Action::Status {} => unreachable!(),
    };
    tokio::task::spawn_blocking(move || display(fleet(request)?).map(Some)).await?
}

#[tauri::command]
pub async fn private_workforce(
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<Option<Value>, String> {
    if super::verifying() || window.label() != "main" {
        return Err("Private workforce unavailable".into());
    }
    execute(&window, action)
        .await
        .map_err(|_| "Refresh private workforce and check the local wallet and request.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> Owner {
        Owner {
            device: "a".repeat(64),
            address: format!("0x{}", "11".repeat(20)),
            chain_id: 0x4b4954000001,
            since: 7,
        }
    }

    #[test]
    fn only_known_actions_and_public_identity_fields() {
        let expected = owner();
        let mut action = json!({"action":"enable","expires_at":301,"owner":{
            "device":expected.device,"address":expected.address,"chain_id":expected.chain_id,"since":7}});
        assert!(serde_json::from_value::<Action>(action.clone()).is_ok());
        for extra in ["receipt", "path", "request", "approved", "key"] {
            let mut invalid = action.clone();
            invalid[extra] = json!("unexpected");
            assert!(serde_json::from_value::<Action>(invalid).is_err());
        }
        action["owner"]["response"] = json!("unexpected");
        assert!(serde_json::from_value::<Action>(action).is_err());
        assert!(serde_json::from_value::<super::super::Intent>(json!("fleet")).is_err());
    }

    #[test]
    fn compare_disposable_pairing_device_and_approval_deadline() {
        let expected = owner();
        let mut view = json!({"enabled":false,"local_id":expected.device,"expires_at":301,"pending":"fixture"});
        let wallet = json!({"state":"paired","contract_wallet":false,
            "chain_id":expected.chain_id,"address":expected.address,"since":7});
        assert!(expected.check(&view, &wallet, Some(301), 300).is_ok());
        assert!(expected.check(&view, &wallet, None, 300).is_err());
        assert!(expected.check(&view, &wallet, Some(302), 300).is_err());
        assert!(expected.check(&view, &wallet, Some(301), 301).is_err());
        for (k, value) in [
            ("state", json!("pending")),
            ("address", json!(format!("0x{}", "22".repeat(20)))),
            ("chain_id", json!(expected.chain_id + 1)),
            ("contract_wallet", json!(true)),
            ("since", json!(8)),
        ] {
            let mut different = wallet.clone();
            different[k] = value;
            assert!(expected.check(&view, &different, Some(301), 300).is_err());
        }
        view["pending"] = Value::Null;
        view["expires_at"] = Value::Null;
        assert!(expected.check(&view, &wallet, None, 300).is_ok());
        view["local_id"] = json!("b".repeat(64));
        assert!(expected.check(&view, &wallet, None, 300).is_err());
    }

    #[test]
    fn redact_pending_and_allow_block_only_for_a_current_peer() {
        let device = "a".repeat(64);
        let id = "b".repeat(64);
        let view = json!({"enabled":false,"direct":true,"local_id":device,"expires_at":301,
            "pending":"private-request","nodes":[],"debug":"private-field"});
        let pending = display(view).unwrap();
        assert_eq!(pending["pending"], true);
        assert!(!pending.to_string().contains("private-"));
        let mut active = json!({"enabled":true,"direct":true,"local_id":device,"expires_at":901,
            "pending":null,"nodes":[{"id":id,"hardware":"private-field","agents":[
                {"name":"Fixture AA","state":"working","project":"Project abcd1234","extra":"private-field"}]}]});
        assert!(
            !display(active.clone())
                .unwrap()
                .to_string()
                .contains("private-")
        );
        assert!(check_peer(&active, &device, &id, 901, 900).is_ok());
        assert!(check_peer(&active, &device, &device, 901, 900).is_err());
        assert!(check_peer(&active, &device, &"c".repeat(64), 901, 900).is_err());
        assert!(check_peer(&active, &device, &id, 901, 901).is_err());
        assert!(check_peer(&active, &device, &id, 902, 900).is_err());
        active["nodes"][0]["agents"][0]["project"] = json!("private-title");
        assert!(display(active).is_err());
    }
}
