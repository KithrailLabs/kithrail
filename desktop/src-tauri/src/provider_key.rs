//! Let a person add an API key without sending it through the webview,
//! dashboard RPC, command arguments, environment or a temporary file.
use super::consent::Prompt;
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::Write, process::Stdio};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Claude,
    Cursor,
}
impl Service {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Cursor => "Cursor",
        }
    }
    pub(super) fn alias(self, account: &str) -> Result<String> {
        ensure!(
            !account.is_empty()
                && account.len() <= 64
                && !matches!(account, "." | ".." | "codex-included" | "claude-included")
                && account
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "Use a short, nonsecret account alias"
        );
        Ok(format!(
            "provider/{}/{account}",
            self.title().to_ascii_lowercase()
        ))
    }
}

fn validate(key: &str) -> Result<()> {
    let key = key.trim();
    ensure!(
        (1..=65536).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic()),
        "Enter a single API key with no spaces or line breaks"
    );
    Ok(())
}

fn unassigned(account: &str, snapshot: &Value) -> Result<()> {
    ensure!(
        snapshot["account"] == account
            && snapshot["models"].as_array().is_some_and(Vec::is_empty)
            && snapshot["allowance"]["outstanding"]
                .as_object()
                .is_some_and(|holds| holds.is_empty()),
        "This alias has assigned models or pending calls. Check the saved connection and review account history before changing keys."
    );
    Ok(())
}

fn check_account(account: &str) -> Result<()> {
    let status = rpc(&home(), &json!({"op":"account","account":account}))?;
    unassigned(account, &status)
}

fn save(account: &str, alias: &str, key: Zeroizing<String>) -> Result<()> {
    validate(&key)?;
    check_account(account)?;
    write_new_key(alias, key)
}

pub(super) fn write_new_key(alias: &str, key: Zeroizing<String>) -> Result<()> {
    let mut command = super::client_command()?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["credential", "--create-only", alias]);
    for name in [
        "HOME",
        "USER",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut child = command
        .spawn()
        .context("Could not start the local credential helper")?;
    let written = child
        .stdin
        .take()
        .context("Could not open the private key pipe")?
        .write_all(key.trim().as_bytes());
    drop(key);
    let status = child.wait()?;
    ensure!(
        status.success() && written.is_ok(),
        "Key was not added. Check the key format and unlock the operating system credential store. Existing keys cannot be overwritten."
    );
    Ok(())
}

#[cfg(target_os = "macos")]
fn ask(_: &tauri::WebviewWindow, title: &str, detail: &str) -> Result<Option<Zeroizing<String>>> {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSSecureTextField};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    let mtm = MainThreadMarker::new().context("A native window is required")?;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(detail));
    let field = NSSecureTextField::initWithFrame(
        NSSecureTextField::alloc(mtm),
        NSRect::new(NSPoint::new(0., 0.), NSSize::new(360., 26.)),
    );
    field.setPlaceholderString(Some(&NSString::from_str("API key")));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    let _ = alert.addButtonWithTitle(&NSString::from_str("Save key"));
    let _ = alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    let result = (alert.runModal() == NSAlertFirstButtonReturn)
        .then(|| Zeroizing::new(field.stringValue().to_string()));
    field.setStringValue(&NSString::from_str(""));
    Ok(result)
}

#[cfg(target_os = "linux")]
fn ask(
    window: &tauri::WebviewWindow,
    title: &str,
    detail: &str,
) -> Result<Option<Zeroizing<String>>> {
    use gtk::{ResponseType, prelude::*};
    let parent = window.gtk_window().context("A native window is required")?;
    let dialog = gtk::Dialog::with_buttons(
        Some(title),
        Some(&parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        &[
            ("Cancel", ResponseType::Cancel),
            ("Save key", ResponseType::Accept),
        ],
    );
    let area = dialog.content_area();
    area.set_border_width(18);
    area.set_spacing(12);
    let note = gtk::Label::new(Some(detail));
    note.set_max_width_chars(48);
    note.set_line_wrap(true);
    area.add(&note);
    let field = gtk::Entry::new();
    field.set_visibility(false);
    field.set_input_purpose(gtk::InputPurpose::Password);
    field.set_input_hints(gtk::InputHints::NO_SPELLCHECK);
    field.set_placeholder_text(Some("API key"));
    field.set_activates_default(true);
    dialog.set_default_response(ResponseType::Accept);
    area.add(&field);
    dialog.show_all();
    field.grab_focus();
    let result =
        (dialog.run() == ResponseType::Accept).then(|| Zeroizing::new(field.text().to_string()));
    field.set_text("");
    dialog.close();
    Ok(result)
}

#[tauri::command]
pub async fn add_provider_key(
    window: tauri::WebviewWindow,
    service: Service,
    account: String,
) -> Result<bool, String> {
    if super::verifying() || window.label() != "main" {
        return Err("Key entry unavailable".into());
    }
    let alias = service.alias(&account).map_err(|e| e.to_string())?;
    let _prompt = Prompt::claim().map_err(|e| e.to_string())?;
    let name = account.clone();
    tokio::task::spawn_blocking(move || check_account(&name).map_err(|e| e.to_string()))
        .await
        .map_err(|_| "Could not check account status")??;
    let title = format!("Add your {} API key", service.title());
    let detail = format!(
        "Save a new key for {account} in this computer’s credential store. Kithrail won’t replace a saved key. This step does not authorize usage or spending."
    );
    let (send, receive) = tokio::sync::oneshot::channel();
    let parent = window.clone();
    window
        .run_on_main_thread(move || {
            let _ = send.send(ask(&parent, &title, &detail).map_err(|e| e.to_string()));
        })
        .map_err(|_| "Could not open the native key dialog")?;
    let Some(key) = receive.await.map_err(|_| "Key dialog closed")?? else {
        return Ok(false);
    };
    tokio::task::spawn_blocking(move || {
        save(&account, &alias, key)
            .map(|_| true)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "The local key helper stopped")?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_missing_key_cannot_reactivate_existing_assignments() -> Result<()> {
        let mut account = json!({"account":"work","models":[],"allowance":{"outstanding":{}}});
        unassigned("work", &account)?;
        assert!(unassigned("other", &account).is_err());
        assert!(unassigned("work", &json!({"account":"work"})).is_err());
        account["models"] = json!([{"id":"active"}]);
        assert!(unassigned("work", &account).is_err());
        account["models"] = json!([]);
        account["allowance"]["outstanding"] = json!({"pending":{"units":1}});
        assert!(unassigned("work", &account).is_err());
        Ok(())
    }

    #[test]
    fn only_new_api_credentials_can_be_requested() -> Result<()> {
        for value in ["codex", "github", "local", "../cursor"] {
            assert!(serde_json::from_value::<Service>(serde_json::json!(value)).is_err());
        }
        for name in [
            "",
            "..",
            "codex-included",
            "claude-included",
            "other/key",
            "line\nbreak",
            "a b",
            "💭",
        ] {
            assert!(Service::Claude.alias(name).is_err());
        }
        assert_eq!(Service::Claude.alias("work-1")?, "provider/claude/work-1");
        assert_eq!(Service::Cursor.alias("studio")?, "provider/cursor/studio");
        let current = Prompt::claim()?;
        assert!(Prompt::claim().is_err());
        drop(current);
        let _next = Prompt::claim()?;
        assert!(validate("abc.def_3-4").is_ok());
        for bad in ["", "   ", "example one", "line\ntwo", "bad\0"] {
            assert!(validate(bad).is_err());
        }
        Ok(())
    }
}

#[cfg(windows)]
fn ask(
    window: &tauri::WebviewWindow,
    title: &str,
    detail: &str,
) -> Result<Option<Zeroizing<String>>> {
    use windows_sys::Win32::{Foundation::ERROR_CANCELLED, Security::Credentials::*};
    let text = format!(
        "{detail}\nUse the password field for the API key. Do not enter a Windows password."
    );
    ensure!(
        !title.contains('\0') && !text.contains('\0'),
        "Invalid credential description"
    );
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let caption = wide(title);
    let message = wide(&text);
    let target = wide("Kithrail");
    let info = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        hwndParent: window.hwnd()?.0,
        pszMessageText: message.as_ptr(),
        pszCaptionText: caption.as_ptr(),
        hbmBanner: std::ptr::null_mut(),
    };
    let mut label = Zeroizing::new(vec![0u16; CREDUI_MAX_USERNAME_LENGTH as usize + 1]);
    let name = wide("API key");
    label[..name.len()].copy_from_slice(&name);
    let mut secret = Zeroizing::new(vec![0u16; (CRED_MAX_CREDENTIAL_BLOB_SIZE as usize / 2) + 1]);
    let mut save = 0;
    // SAFETY: the modal call borrows live buffers of the stated lengths.
    // Windows must never save this separately or prefill an existing login.
    let status = unsafe {
        CredUIPromptForCredentialsW(
            &info,
            target.as_ptr(),
            std::ptr::null(),
            0,
            label.as_mut_ptr(),
            label.len() as u32,
            secret.as_mut_ptr(),
            secret.len() as u32,
            &mut save,
            CREDUI_FLAGS_GENERIC_CREDENTIALS
                | CREDUI_FLAGS_ALWAYS_SHOW_UI
                | CREDUI_FLAGS_DO_NOT_PERSIST
                | CREDUI_FLAGS_KEEP_USERNAME
                | CREDUI_FLAGS_EXCLUDE_CERTIFICATES,
        )
    };
    if status == ERROR_CANCELLED {
        return Ok(None);
    }
    ensure!(status == 0, "Could not open the native key dialog");
    let len = secret
        .iter()
        .position(|&x| x == 0)
        .context("Invalid API key")?;
    ensure!(
        len + 1 < secret.len(),
        "Use the credential command for long keys"
    );
    Ok(Some(Zeroizing::new(String::from_utf16(&secret[..len])?)))
}
