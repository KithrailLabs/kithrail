//! Serialize owner prompts and take the affirmative response only from a
//! native dialog. The webview cannot supply the approved RPC request.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);
pub(super) struct Prompt;
impl Prompt {
    pub(super) fn claim() -> Result<Self> {
        ensure!(
            !ACTIVE.swap(true, Ordering::AcqRel),
            "Finish the open confirmation first"
        );
        Ok(Self)
    }
}
impl Drop for Prompt {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

pub(super) struct Review {
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) button: &'static str,
    pub(super) request: Value,
}

// Keep the confirmation in the native process. Cancel is the default
// action even if Return is still down when the webview opens the prompt.
#[cfg(target_os = "macos")]
fn confirm(_: &tauri::WebviewWindow, review: &Review) -> Result<bool> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertStyle};
    use objc2_foundation::NSString;
    let mtm = MainThreadMarker::new().context("A native window is required")?;
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(&review.title));
    alert.setInformativeText(&NSString::from_str(&review.detail));
    let _ = alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    let _ = alert.addButtonWithTitle(&NSString::from_str(review.button));
    Ok(alert.runModal() == NSAlertSecondButtonReturn)
}

#[cfg(target_os = "linux")]
fn confirm(window: &tauri::WebviewWindow, review: &Review) -> Result<bool> {
    use gtk::{ResponseType, prelude::*};
    let parent = window.gtk_window().context("A native window is required")?;
    let dialog = gtk::MessageDialog::new(
        Some(&parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        gtk::MessageType::Warning,
        gtk::ButtonsType::None,
        &review.title,
    );
    dialog.set_secondary_text(Some(&review.detail));
    dialog.add_button("Cancel", ResponseType::Cancel);
    dialog.add_button(review.button, ResponseType::Accept);
    dialog.set_default_response(ResponseType::Cancel);
    let accepted = dialog.run() == ResponseType::Accept;
    dialog.close();
    Ok(accepted)
}

pub(super) async fn present(
    window: &tauri::WebviewWindow,
    review: Review,
) -> Result<Option<Value>, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let parent = window.clone();
    window
        .run_on_main_thread(move || {
            let accepted = confirm(&parent, &review)
                .map(|ok| ok.then_some(review.request))
                .map_err(|e| e.to_string());
            let _ = send.send(accepted);
        })
        .map_err(|_| "Could not open the system confirmation")?;
    receive.await.map_err(|_| "System confirmation closed")?
}
