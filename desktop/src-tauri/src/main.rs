//! Thin local client. Closing this process leaves kithraild running. Only the
//! small UI intent set below crosses the IPC boundary.
mod account;
mod consent;
mod cursor_auth;
mod farm;
mod files;
mod fleet;
mod provider_key;
mod publication;
mod study;
mod supervision;
mod upgrade;
use kithrail_protocol::{home, rpc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tauri::{
    Emitter, Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Intent {
    PhysicalLimits,
    Farm,
    Agent,
    Status,
    Rewards,
    ConfirmMachine,
    TrackVolume,
    Doctor,
    CheckRelease,
    InspectIntake,
    EnableIntake,
    DisableIntake,
    CheckIntake,
    IntakeStatus,
    DismissIntake,
    MaintenanceStatus,
    RenewalWindow,
    StopRenewals,
    CheckGuest,
    CheckGraphics,
    Portrait,
    LocalTemplate,
    PreviewCheckouts,
    ConnectCheckouts,
    GameTemplate,
    KithrailTemplate,
    InspectRepository,
    InspectRevisions,
    UpdateRevisions,
    PreviewRepository,
    ImportRepository,
    CreateExample,
    CreateTeamExample,
    Create,
    UpdateProject,
    Objective,
    Steer,
    Plan,
    Audience,
    Announce,
    Message,
    Mention,
    Respond,
    Note,
    Answer,
    Reopen,
    Cancel,
    Permit,
    VisualAssessment,
    Pause,
    StopLocal,
    PreviewCompute,
    OfferCompute,
    EndOffer,
    VerifyHoldings,
    ChangeTrial,
    Outcome,
    NetworkActivity,
    Recap,
    ChallengeFinding,
    ResolveFinding,
    ReviewGroups,
    RetryReview,
    Contribute,
    Account,
    BillingHistory,
    Withdraw,
    WithdrawPublisher,
    Thread,
    Decisions,
    Decision,
    Search,
    Symbols,
    Evidence,
    Patch,
    Invite,
    Join,
    Revoke,
    Ticket,
    Pair,
    Profile,
    Refresh,
    SetupEnvironment,
    SetupLocal,
    SetupTeam,
    ProjectFocus,
    SetProjectFocus,
    ModelLicenses,
    SetModelLicenses,
    OllamaTerms,
    InspectOllama,
    ImportOllama,
    TestOllama,
    ModelTrials,
    RetestLocal,
    SetModelTrials,
    TrialTerms,
    InspectCargo,
    PrepareCargo,
    RemoveCargo,
    CancelInstall,
    CodexLogin,
    CodexLogout,
    CancelLogin,
    ProviderModels,
    SetupProvider,
    Detach,
    Baseline,
    BenchmarkModel,
    BenchmarkEdits,
    Adoption,
    Share,
}
#[derive(Serialize, Deserialize)]
struct Request {
    op: Intent,
    #[serde(flatten)]
    data: serde_json::Map<String, Value>,
}

#[tauri::command]
async fn control(request: Request) -> Result<Value, String> {
    let data = serde_json::to_value(request).map_err(|e| e.to_string())?;
    if data["op"] == "enable_intake" && !data["request"]["issue_hold"].is_null() {
        return Err("Confirm issue payment terms in the native dialog".into());
    }
    if data["op"] == "farm"
        && !matches!(
            data["request"]["action"].as_str(),
            Some("status" | "revoke" | "stop")
        )
    {
        return Err(
            "Pin schedulers and import permits through the local administration tool".to_owned(),
        );
    }
    // File imports, registration and challenges require a native picker.
    // The webview cannot submit wallet responses through generic control.
    if data["op"] == "rewards"
        && !matches!(
            data["request"]["action"].as_str(),
            Some(
                "status"
                    | "enable"
                    | "disable"
                    | "revoke"
                    | "withdraw"
                    | "parts"
                    | "forget_pool_statement"
                    | "forget_statement"
            )
        )
    {
        return Err("Use the native wallet file commands".to_owned());
    }
    tokio::task::spawn_blocking(move || {
        let dir = home();
        let mut reply = rpc(&dir, &data).map_err(|e| e.to_string())?;
        if data["op"] == "status" {
            upgrade::annotate(&dir, &mut reply).map_err(|e| e.to_string())?;
        }
        Ok(reply)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn connect(dir: &Path) -> anyhow::Result<()> {
    connect_as(dir, verifying())
}

// Device sign-in is available before project enrollment. The webview cannot
// supply paths, CLI flags, URLs, credentials, prompts or project identifiers.
#[tauri::command]
async fn claude_code_auth(
    auth: tauri::State<'_, kithrail_claude_code::Auth>,
    action: kithrail_claude_code::Action,
) -> Result<kithrail_claude_code::Status, String> {
    auth.run(&home(), action).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn cancel_claude_code_login(auth: tauri::State<'_, kithrail_claude_code::Auth>) {
    auth.cancel();
}

/// Use the installed sibling for every privileged command. Windows requires
/// its system directory and a per-user profile, even without a console.
fn client_command() -> anyhow::Result<Command> {
    let executable = std::env::current_exe()?
        .with_file_name(format!("kithraild{}", std::env::consts::EXE_SUFFIX));
    anyhow::ensure!(
        executable.is_file() && !executable.is_symlink(),
        "install kithraild alongside Kithrail"
    );
    let mut cmd = Command::new(&executable);
    cmd.env_clear();
    #[cfg(unix)]
    cmd.current_dir("/");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.current_dir(
            executable
                .parent()
                .ok_or_else(|| anyhow::anyhow!("Missing program directory"))?,
        )
        .creation_flags(kithrail_windows::NO_WINDOW);
        for key in [
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "LOCALAPPDATA",
            "APPDATA",
            "USERPROFILE",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    Ok(cmd)
}

fn node_command(offline: bool) -> anyhow::Result<Command> {
    let mut cmd = client_command()?;
    cmd.arg("serve");
    if offline {
        cmd.arg("--offline");
    }
    // Pass only the desktop session information needed by the node.
    for key in [
        "HOME",
        "USER",
        "PATH",
        "XDG_DATA_HOME",
        "XDG_SESSION_ID",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "TMPDIR",
        "KITHRAIL_HOME",
        "KITHRAIL_KEY_FILE",
    ] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}

// The first open can verify an encrypted pre-upgrade copy and replay the
// project's entire signed history before the control socket becomes available.
const PROFILE_OPEN_LIMIT: Duration = Duration::from_secs(90);

// No renderer-supplied network options. Only the upgrade handoff can pass
// an explicit direct mode, after checking the current daemon's live status.
fn dashboard_start(mut command: Command, verification: bool) -> Command {
    command.arg(if verification {
        "--offline"
    } else {
        "--resume-network"
    });
    command
}

#[test]
fn dashboard_start_always_pins_or_resumes_the_peer_mode() {
    for (verify, mode) in [(false, "--resume-network"), (true, "--offline")] {
        let mut cmd = Command::new("kithraild");
        cmd.arg("serve");
        let launch = dashboard_start(cmd, verify);
        assert!(launch.get_args().eq(["serve", mode]));
    }
}

fn connect_as(dir: &Path, offline: bool) -> anyhow::Result<()> {
    if rpc(dir, &json!({"op":"revision"})).is_ok() {
        return Ok(());
    }
    let mut child = dashboard_start(node_command(false)?, offline).spawn()?;
    let started = std::time::Instant::now();
    while started.elapsed() < PROFILE_OPEN_LIMIT {
        if rpc(dir, &json!({"op":"revision"})).is_ok() {
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            anyhow::bail!(
                "Cannot launch kithraild. For loopback, a fixed port or a relay, start the service with its original settings and reconnect. Otherwise check the private profile, available disk space and credential store."
            )
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    anyhow::bail!(
        "The node is still opening your profile. Leave it running and reconnect after startup."
    )
}

#[tauri::command]
async fn connect_node() -> Result<(), String> {
    tokio::task::spawn_blocking(|| connect(&home()).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}
fn verifying() -> bool {
    std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--verify-desktop")
}
#[tauri::command]
fn dashboard_ready(app: tauri::AppHandle, version: u16) {
    if verifying() && version == 1 {
        #[cfg(target_os = "macos")]
        {
            let window = app.get_webview_window("main").expect("verification window");
            if window.is_visible().unwrap_or(true) || window.is_focused().unwrap_or(true) {
                eprintln!("The verification window became visible or focused");
                app.exit(1);
                return;
            }
            println!("Verified hidden and unfocused dashboard");
        }
        println!("Kithrail dashboard connected");
        app.exit(0);
    }
}

#[cfg(target_os = "linux")]
fn tray_available() -> bool {
    // The tray library panics if neither optional host library can be
    // loaded. A desktop session without an indicator can still run Kithrail.
    // Keep the loader handle for the entire lifetime of the GTK process.
    static INDICATOR: std::sync::OnceLock<Option<libloading::Library>> = std::sync::OnceLock::new();
    INDICATOR
        .get_or_init(|| {
            ["libayatana-appindicator3.so.1", "libappindicator3.so.1"]
                .iter()
                .find_map(|name| {
                    // SAFETY: identical fixed system libraries used by the Tauri tray,
                    // probed only during application setup on the GTK main thread.
                    unsafe { libloading::Library::new(name).ok() }
                })
        })
        .is_some()
}
#[cfg(not(target_os = "linux"))]
fn tray_available() -> bool {
    true
}

fn main() {
    let mut context = tauri::generate_context!();
    if verifying() {
        assert!(
            std::env::var_os("KITHRAIL_KEY_FILE").is_some()
                && std::env::var_os("KITHRAIL_HOME").is_some(),
            "use a separate test profile"
        );
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
            window.focus = false;
            window.focusable = false;
            window.incognito = true;
        }
    }
    let builder = tauri::Builder::default();
    // A hidden window alone still lets AppKit activate the process and
    // interrupt the foreground app. Apply this before the event loop starts.
    #[cfg(target_os = "macos")]
    let builder = builder
        .activate_ignoring_other_apps(!verifying())
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Focused(true)) && verifying() {
                eprintln!("Unexpected activation during desktop verification");
                window.app_handle().exit(1);
            }
        });
    let app = builder
        .manage(kithrail_claude_code::Auth::default())
        .invoke_handler(tauri::generate_handler![
            control,
            claude_code_auth,
            cancel_claude_code_login,
            connect_node,
            upgrade::restart_paused_node,
            dashboard_ready,
            files::choose_repository,
            files::choose_ollama_directory,
            files::save_record,
            files::pair_wallet,
            fleet::private_workforce,
            files::contract_challenge,
            files::import_statement,
            files::import_pool_statement,
            files::verify_backup,
            study::model_study,
            supervision::supervise_device,
            farm::release_farm_hold,
            farm::hold::create_farm_hold,
            farm::intake::enable_held_issues,
            farm::objective::create_held_objective,
            farm::plan_farm_hold,
            farm::pickup::public_task_pickup,
            farm::pin::pin_farm_scheduler,
            provider_key::add_provider_key,
            cursor_auth::cursor_login,
            account::review_account,
            publication::review_publication
        ])
        .setup(|app| {
            if verifying() {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(30));
                    handle.exit(1);
                });
            }
            let test_without_tray = cfg!(target_os = "macos") && verifying();
            if !test_without_tray && tray_available() {
                let show = MenuItem::with_id(app, "show", "Open Kithrail", true, None::<&str>)?;
                let stop = MenuItem::with_id(app, "stop", "Stop local work", true, None::<&str>)?;
                let exit = MenuItem::with_id(app, "quit", "Quit dashboard", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show, &stop, &exit])?;
                let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("Kithrail");
                if let Some(icon) = app.default_window_icon() {
                    tray = tray.icon(icon.clone());
                }
                tray.on_menu_event(|app, e| match e.id().as_ref() {
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "stop" => {
                        std::thread::spawn(|| {
                            let _ = rpc(&home(), &json!({"op":"stop_local"}));
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            } else if !test_without_tray {
                eprintln!("System tray unavailable. Use the dashboard for local controls.");
            }
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut last = None;
                loop {
                    std::thread::sleep(Duration::from_millis(700));
                    let now = rpc(&home(), &json!({"op":"revision"}))
                        .ok()
                        .and_then(|n| n.as_u64());
                    if now != last {
                        let _ = handle.emit("organization-changed", now);
                        last = now;
                    }
                }
            });
            Ok(())
        })
        .build(context)
        .expect("cannot launch Kithrail dashboard");
    #[cfg(target_os = "macos")]
    let app = if verifying() {
        let mut hidden = app;
        hidden.set_activation_policy(tauri::ActivationPolicy::Prohibited);
        hidden
    } else {
        app
    };
    app.run(|_, _| {});
}
