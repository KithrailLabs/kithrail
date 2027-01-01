//! The webview supplies only record identifiers. A destination must be
//! selected in a native dialog on this computer for every individual export.
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Export {
    PairChallenge {
        chain_id: u64,
        address: String,
    },
    AgentRegistration {
        project: String,
        agent: String,
    },
    WorkHandoff {
        project: String,
        agent: String,
        candidate: String,
        role: String,
        contribution: String,
        acknowledge_private: bool,
    },
    Patch {
        project: String,
        candidate: String,
        repo: String,
    },
    Artifact {
        project: String,
        object: String,
    },
    Document {
        project: String,
        candidate: String,
    },
    Example {
        project: String,
        candidate: String,
    },
    Backup,
    Recovery,
    LinuxWorker,
}
impl Export {
    fn labels(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::PairChallenge { .. } => (
                "Save a pairing request for your private testnet wallet",
                "Kithrail pairing request",
                "json",
            ),
            Self::AgentRegistration { .. } => (
                "Allow future reward submissions for this worker and save its registration",
                "Kithrail worker registration",
                "json",
            ),
            Self::WorkHandoff { .. } => (
                "Save a private record linking wallet, device, operators and verified work",
                "Kithrail private contribution",
                "json",
            ),
            Self::Patch { .. } => (
                "Save a Git patch for inspection",
                "Kithrail change",
                "patch",
            ),
            Self::Example { .. } => (
                "Save the reviewed exercise and record completion",
                "Valley Express",
                "bundle",
            ),
            Self::Document { .. } => (
                "Save approved text without encryption",
                "Kithrail document",
                "txt",
            ),
            Self::Artifact { .. } => (
                "Save an unencrypted copy of this artifact",
                "Kithrail evidence",
                "json",
            ),
            Self::LinuxWorker => (
                "Save the headless Linux worker",
                "kithrail-linux-x86_64.tar",
                "gz",
            ),
            Self::Backup => (
                "Save an encrypted backup of this node",
                "Kithrail backup",
                "kithrail-db",
            ),
            Self::Recovery => (
                "Save the private device key on separate offline storage",
                "Kithrail recovery",
                "kithrail-key",
            ),
        }
    }
    fn write(self, path: PathBuf) -> Result<Value> {
        ensure!(
            path.is_absolute() && path.extension().is_some_and(|ext| ext == self.labels().2),
            "use the suggested file extension"
        );
        ensure!(
            !path.try_exists()?,
            "choose a new name to avoid overwriting an existing file"
        );
        let name = path
            .file_name()
            .context("missing filename")?
            .to_string_lossy()
            .into_owned();
        let request = match self {
            Self::PairChallenge { chain_id, address } => {
                ensure!(
                    chain_id >> 24 == 0x4b4954
                        && chain_id & 0xffffff != 0
                        && address.len() == 42
                        && address
                            .strip_prefix("0x")
                            .is_some_and(|s| s.bytes().all(|c| c.is_ascii_hexdigit())),
                    "choose a private testnet and public address"
                );
                let bytes = reward_export(
                    reward_client()?
                        .arg("challenge")
                        .arg("--chain-id")
                        .arg(chain_id.to_string())
                        .arg("--address")
                        .arg(address),
                    &path,
                    PAIRING_UNCONFIRMED,
                )?;
                return Ok(json!({"name":name,"bytes":bytes}));
            }
            Self::AgentRegistration { project, agent } => {
                let bytes = reward_export(
                    reward_client()?
                        .arg("registration")
                        .arg(format!("--project={project}"))
                        .arg(format!("--agent={agent}")),
                    &path,
                    "Registration export unconfirmed. The worker grant may already be active. Check project grants. Choose End grant for this worker if unintended.",
                )?;
                return Ok(json!({"name":name,"bytes":bytes}));
            }
            Self::WorkHandoff {
                project,
                agent,
                candidate,
                role,
                contribution,
                acknowledge_private,
            } => {
                let hash = |value: &str| {
                    value.len() == 64
                        && value
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                };
                ensure!(
                    acknowledge_private
                        && matches!(
                            role.as_str(),
                            "authored"
                                | "approved"
                                | "checks_passed"
                                | "found_regression"
                                | "reproduced_regression"
                        )
                        && hash(&candidate)
                        && (hash(&agent) || agent == "device")
                        && hash(&contribution)
                        && !project.is_empty()
                        && project.len() <= 128
                        && project
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                    "choose one contribution and confirm private metadata"
                );
                let ok = reward_client()?
                    .arg("handoff")
                    .arg(format!("--project={project}"))
                    .arg(format!("--candidate={candidate}"))
                    .arg(format!("--agent={agent}"))
                    .arg(format!("--kind={role}"))
                    .arg(format!("--contribution={contribution}"))
                    .arg("--acknowledge-private")
                    .arg("--output")
                    .arg(&path)
                    .status()?
                    .success();
                ensure!(
                    ok,
                    "check independent evidence, membership and registration, then choose a new private file"
                );
                return Ok(json!({"name":name,"bytes":path.metadata()?.len()}));
            }
            Self::Patch {
                project,
                candidate,
                repo,
            } => {
                json!({"op":"save_patch","project":project,"candidate":candidate,"repo":repo,"output":path})
            }
            Self::Example { project, candidate } => {
                json!({"op":"finish_example","project":project,"candidate":candidate,"output":path})
            }
            Self::Document { project, candidate } => {
                json!({"op":"save_document","project":project,"candidate":candidate,"output":path})
            }
            Self::Artifact { project, object } => {
                json!({"op":"export","project":project,"object":object,"output":path})
            }
            Self::Backup => json!({"op":"backup","path":path}),
            Self::LinuxWorker => {
                let result = super::client_command()?
                    .stdin(Stdio::null())
                    .arg("--home")
                    .arg("/")
                    .arg("export-worker")
                    .arg(&path)
                    .output()?;
                ensure!(
                    result.status.success(),
                    "Could not save the verified worker. Choose a new .tar.gz filename and check available space."
                );
                let report: Value = serde_json::from_slice(&result.stdout)?;
                return Ok(json!({"name":name,"bytes":report["bytes"],"sha256":report["sha256"]}));
            }
            Self::Recovery => {
                // Recovery keys are written by the trusted CLI. Neither the
                // renderer nor the IPC protocol ever receives the seed.
                let mut cmd = super::client_command()?;
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                for key in [
                    "HOME",
                    "USER",
                    "XDG_DATA_HOME",
                    "XDG_RUNTIME_DIR",
                    "DBUS_SESSION_BUS_ADDRESS",
                    "KITHRAIL_KEY_FILE",
                ] {
                    if let Some(value) = std::env::var_os(key) {
                        cmd.env(key, value);
                    }
                }
                ensure!(
                    cmd.arg("--home")
                        .arg(home())
                        .arg("recovery")
                        .arg(&path)
                        .status()?
                        .success(),
                    "could not export the recovery key. Check the credential store and destination"
                );
                return Ok(json!({"name":name}));
            }
        };
        rpc(&home(), &request)?;
        Ok(json!({"name":name,"bytes":path.metadata()?.len()}))
    }
}

fn reward_client() -> Result<std::process::Command> {
    let mut cmd = super::client_command()?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .arg("--home")
        .arg(home())
        .arg("rewards");
    Ok(cmd)
}

const PAIRING_UNCONFIRMED: &str = "Pairing export unconfirmed. A request may already be pending. Check the wallet details and choose Cancel request if you need to start over.";

// Only a byte count from the CLI's publication receipt crosses the bridge.
// Never send native paths, raw CLI output or wallet data to the renderer.
fn reward_export(
    cmd: &mut std::process::Command,
    path: &Path,
    warning: &'static str,
) -> Result<u64> {
    ensure!(
        path.is_absolute()
            && path.extension().is_some_and(|ext| ext == "json")
            && path
                .parent()
                .is_some_and(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()))
            && matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
        "No reward request was sent. Choose a new JSON file in a writable folder."
    );
    let child = cmd
        .arg("--output")
        .arg(path)
        .stdout(Stdio::piped())
        .spawn()
        .context("Could not start the reward client. No request was sent.")?;
    let output = child.wait_with_output().context(warning)?;
    ensure!(output.status.success(), "{}", warning);
    let receipt: Value = serde_json::from_slice(&output.stdout).context(warning)?;
    receipt["bytes"]
        .as_u64()
        .filter(|n| (1..=4096).contains(n))
        .context(warning)
}

/// A contract authorization is not an ordinary personal signature. Confirm
/// the independent local verifier pin outside the webview. The daemon verifies
/// the selected public profile against that exact pin before issuing a request.
#[tauri::command]
pub async fn contract_challenge(
    window: tauri::WebviewWindow,
    expected: String,
) -> Result<bool, String> {
    use super::consent::{Prompt, Review, present};
    if !valid_pin(&expected) {
        return Err(
            "Enter the 64 lowercase hexadecimal characters from the trusted wallet verifier."
                .into(),
        );
    }
    let _guard = Prompt::claim().map_err(|e| e.to_string())?;
    let review = Review {
        title: "Confirm the wallet verifier".into(),
        detail: format!(
            "Compare all 64 characters with the pin on your trusted light or full node.\n\n{expected}\n\nThis verifier can confirm a contract wallet for this device. Continue only if you control it. Use its public profile in the next dialog. This request grants no spending permission."
        ),
        button: "Choose public profile",
        request: Value::Null,
    };
    if present(&window, review).await?.is_none() {
        return Ok(false);
    }
    let Some(profile) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Select the verifier’s public contract profile")
        .add_filter("Kithrail contract profile", &["json"])
        .pick_file()
        .await
    else {
        return Ok(false);
    };
    let Some(output) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Save a new device request for the contract wallet")
        .set_file_name("contract-request.json")
        .add_filter("Kithrail contract request", &["json"])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    let input = profile.path().to_owned();
    let mut dest = output.path().to_owned();
    if dest.extension().is_none() {
        dest.set_extension("json");
    }
    tokio::task::spawn_blocking(move || -> Result<bool,String>{
        let mut cmd=reward_client().map_err(|e|e.to_string())?;
        cmd.arg("contract-challenge").arg("--profile").arg(input).arg("--expected").arg(expected);
        reward_export(&mut cmd, &dest,
            "Contract request export unconfirmed. Check the profile and verifier pin. A request may already be pending. Choose Cancel request if you need to start over.")
            .map(|_| true).map_err(|e| e.to_string())
    }).await.map_err(|e|e.to_string())?
}

fn valid_pin(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

#[tauri::command]
pub async fn pair_wallet(window: tauri::WebviewWindow) -> Result<bool, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose your signed public pairing response")
        .add_filter("Kithrail public pairing response", &["json"])
        .pick_file()
        .await
    else {
        return Ok(false);
    };
    let path = file.path().to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let mut cmd = reward_client().map_err(|e| e.to_string())?;
        if cmd.arg("pair").arg("--response").arg(path).status().is_ok_and(|s| s.success()) {
            Ok(true)
        } else {
            Err("Could not confirm pairing. Check this computer’s pairing status and the wallet response before retrying.".into())
        }
    }).await.map_err(|e|e.to_string())?
}

/// Only the native picker can select a file. No path, raw statement,
/// pairing response or observer secret is returned to the renderer.
#[tauri::command]
pub async fn import_statement(
    window: tauri::WebviewWindow,
    source: Option<String>,
) -> Result<bool, String> {
    if let Some(s) = &source
        && !valid_pin(s)
    {
        return Err("Enter the public source shown on the trusted light client.".into());
    }
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose the signed account statement from your light client")
        .add_filter("Kithrail account statement", &["json"])
        .pick_file()
        .await
    else {
        return Ok(false);
    };
    let path = file.path().to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<bool,String> {
        let mut cmd = reward_client().map_err(|e| e.to_string())?;
        cmd.arg("import-statement").arg("--input").arg(path);
        if let Some(source) = source {
            cmd.arg("--source").arg(source);
        }
        if cmd.status().is_ok_and(|s|s.success()) {
            Ok(true)
        } else {
            Err("Could not confirm the account update. Check the current statement, source and paired account before retrying with a statement less than ten minutes old.".into())
        }
    }).await.map_err(|e|e.to_string())?
}

/// Same observer as the verified account view. A pool report cannot set the pin.
#[tauri::command]
pub async fn import_pool_statement(window: tauri::WebviewWindow) -> Result<bool, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose the signed pool shares from your light client")
        .add_filter("Kithrail pool statement", &["json"])
        .pick_file()
        .await
    else {
        return Ok(false);
    };
    let path = file.path().to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let mut cmd = reward_client().map_err(|e| e.to_string())?;
        if cmd
            .arg("import-pool-statement")
            .arg("--input")
            .arg(path)
            .status()
            .is_ok_and(|s| s.success())
        {
            Ok(true)
        } else {
            Err("Could not verify these shares. Export a fresh selection from the same light client and import it before the block preview expires.".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn choose_repository(window: tauri::WebviewWindow) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose a local Git checkout")
        .pick_folder()
        .await
        .map(|file| file.path().to_owned()))
}

#[tauri::command]
pub async fn choose_ollama_directory(
    window: tauri::WebviewWindow,
) -> Result<Option<PathBuf>, String> {
    Ok(rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose the Ollama models folder containing manifests and blobs")
        .pick_folder()
        .await
        .map(|file| file.path().to_owned()))
}

#[tauri::command]
pub async fn save_record(
    window: tauri::WebviewWindow,
    record: Export,
) -> Result<Option<Value>, String> {
    let (title, name, suffix) = record.labels();
    let file = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title(title)
        .set_file_name(format!("{name}.{suffix}"))
        .add_filter(name, &[suffix])
        .save_file()
        .await;
    let Some(file) = file else { return Ok(None) };
    let mut dest = file.path().to_path_buf();
    if dest.extension().is_none() {
        dest.set_extension(suffix);
    }
    tokio::task::spawn_blocking(move || record.write(dest).map(Some).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Native pickers keep both paths under local control. The CLI opens the
/// secret file itself and the webview receives only a validation summary.
#[tauri::command]
pub async fn verify_backup(window: tauri::WebviewWindow) -> Result<Option<Value>, String> {
    let Some(backup) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose the encrypted Kithrail backup to check")
        .add_filter("Kithrail backup", &["kithrail-db"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let Some(key) = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Choose the matching private recovery key")
        .add_filter("Private recovery key", &["kithrail-key"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let backup = backup.path().to_owned();
    let key = key.path().to_owned();
    tokio::task::spawn_blocking(move || {
        check_pair(backup, key).map(Some).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn check_pair(backup: PathBuf, key: PathBuf) -> Result<Value> {
    ensure!(
        backup.is_absolute() && key.is_absolute() && backup != key,
        "select the backup and a separate private recovery key"
    );
    let result = super::client_command()?
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .arg("--home")
        .arg(home())
        .arg("--key-file")
        .arg(&key)
        .arg("verify-backup")
        .arg(&backup)
        .output()?;
    ensure!(
        result.status.success(),
        "Could not verify the pair. Check the backup, the matching recovery key, its owner-only file permissions and available disk space."
    );
    let report: Value = serde_json::from_slice(&result.stdout)?;
    ensure!(
        report["verified"] == true && report["installed"] == false,
        "unexpected verification result"
    );
    Ok(
        json!({"device":report["device"].as_str().context("missing device")?,
        "name":backup.file_name().unwrap_or_default().to_string_lossy(),
        "projects":report["projects"].as_array().context("missing projects")?.len(),
        "bytes":report["bytes"].as_u64().context("missing backup size")?}),
    )
}
