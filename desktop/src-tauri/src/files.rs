//! The webview supplies only record identifiers. A destination must be
//! selected in a native dialog on this computer for every individual export.
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Export {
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
                let exe = std::env::current_exe()?.with_file_name("kithraild");
                ensure!(
                    exe.is_file() && !exe.is_symlink(),
                    "missing Kithrail client"
                );
                let result = Command::new(exe)
                    .env_clear()
                    .current_dir("/")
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
                let exe = std::env::current_exe()?.with_file_name("kithraild");
                ensure!(
                    exe.is_file() && !exe.is_symlink(),
                    "missing local Kithrail installation"
                );
                let mut cmd = Command::new(exe);
                cmd.current_dir("/")
                    .env_clear()
                    .stdin(Stdio::null())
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
    let exe = std::env::current_exe()?.with_file_name("kithraild");
    ensure!(
        exe.is_file() && !exe.is_symlink(),
        "missing local Kithrail installation"
    );
    let result = Command::new(exe)
        .current_dir("/")
        .env_clear()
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
