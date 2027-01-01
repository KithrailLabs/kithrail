use super::*;
pub(super) mod access;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};

fn runtimes() -> &'static [&'static str] {
    &[
        "/usr/bin/node",
        "/usr/local/bin/node",
        #[cfg(target_os = "macos")]
        "/Applications/ChatGPT.app/Contents/Resources/node",
        #[cfg(target_os = "macos")]
        "/opt/homebrew/bin/node",
    ]
}

#[cfg(windows)]
fn executable(_: &Path) -> bool {
    false
}
#[cfg(windows)]
fn private_node(_: &Path) -> Option<PathBuf> {
    None
}
#[cfg(windows)]
fn command(_: &Path, _: &Path, _: &Path, _: bool) -> Result<Command> {
    bail!("No isolated Cursor adapter installed on Windows")
}
#[cfg(unix)]
fn executable(node: &Path) -> bool {
    node.is_absolute()
        && node
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(unix)]
fn private_executable_mode(mode: u32) -> bool {
    matches!(mode & 0o7777, 0o500 | 0o700)
}

/// A standalone runtime can live beside the adapter on a single node. Only
/// accept it in the owner's private adapter tree, never from a checkout or PATH.
#[cfg(unix)]
fn private_node(adapter: &Path) -> Option<PathBuf> {
    let parent = adapter.parent()?;
    // SAFETY: geteuid only reads this process's effective user ID.
    let owner = unsafe { libc::geteuid() };
    let root = parent.join("cursor-node");
    let bin = root.join("bin");
    for dir in [parent, adapter, root.as_path(), bin.as_path()] {
        let meta = dir.symlink_metadata().ok()?;
        if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o7777 != 0o700 {
            return None;
        }
    }
    let node = bin.join("node");
    let meta = node.symlink_metadata().ok()?;
    (node.is_absolute()
        && meta.is_file()
        && meta.uid() == owner
        && meta.nlink() == 1
        && private_executable_mode(meta.mode()))
    .then_some(node)
}

// An existing assignment may outlive a runtime installation. Recheck the
// private path before every use, including model listing and the real send.
fn check_runtime(node: &Path, adapter: &Path) -> Result<()> {
    if let Some(parent) = adapter.parent()
        && node == parent.join("cursor-node/bin/node")
    {
        ensure!(
            private_node(adapter).as_deref() == Some(node),
            "check the permissions and ownership of the private Cursor runtime"
        );
    }
    ensure!(executable(node), "missing Cursor runtime");
    Ok(())
}

/// A file inventory, never a substitute for probing an SDK before use.
/// Do not follow a replaced adapter or an entry point outside its directory.
fn installed(adapter: &Path) -> bool {
    adapter.is_absolute()
        && adapter.parent().is_some_and(|parent| !parent.is_symlink())
        && adapter.symlink_metadata().is_ok_and(|m| m.is_dir())
        && [
            "node_modules",
            "node_modules/@cursor",
            "node_modules/@cursor/sdk",
            "dist",
        ]
        .iter()
        .all(|dir| {
            adapter
                .join(dir)
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir())
        })
        && [
            "node_modules/@cursor/sdk/package.json",
            "dist/main.js",
            "dist/turn.js",
        ]
        .iter()
        .all(|file| {
            adapter
                .join(file)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        })
}

// Borrow the key only while framing the subprocess request. A JSON object
// built with json! would own a second copy through every cancellation path.
#[derive(Serialize)]
struct CatalogRequest<'a> {
    version: u8,
    operation: &'static str,
    key: &'a str,
}
#[derive(Serialize)]
struct TurnRequest<'a> {
    version: u8,
    model: &'a str,
    prompt: &'a Prompt,
    key: &'a str,
}

// The SDK's message may include credentials, so only recognize fixed
// categories emitted by the adapter. Old or malformed errors stay generic.
fn check_frame(frame: &Value) -> Result<()> {
    let Some(code) = frame.get("error") else {
        return Ok(());
    };
    let reason = match code.as_u64().unwrap_or_default() {
        10 => "Cursor sign-in is missing or expired",
        11 => "Cursor has not enabled this SDK feature for this account",
        12 => "Cursor usage limit reached",
        13 => "Cursor stopped at the configured turn limit",
        14 => "Cursor declined permission to run this model",
        15 => "Cursor returned an invalid structured answer",
        16 => "Cursor rejected the model or request configuration",
        17 => "Cursor could not reach its authentication service",
        18 => "Cursor service is unavailable or timed out",
        19 => "Cursor reports an unmet account or model requirement",
        20 => "Cursor request interrupted",
        21 => "This Cursor SDK operation is unsupported",
        22 => "Cursor reported an internal error",
        23 => "Cursor declined a custom system prompt. Update the local adapter",
        24 => "Cursor declined the required SDK turn limits",
        25 => "Cursor declined the requested output schema",
        26 => "Cursor cannot run the selected model",
        30 => "Cursor attempted a tool or subtask outside the broker",
        31 => "Cursor exposed unexpected tools in a text-only turn",
        32 => "Cursor could not confirm the requested fixed model in standard mode",
        33 => "Cursor reply exceeded the size limit",
        34 => "Cursor stopped without completing the turn",
        35 => "Cursor did not return the expected final answer",
        36 => "Cursor did not choose a complete first and last name",
        37 => "Cursor returned an inconsistent usage receipt",
        _ => "Cursor run failed",
    };
    bail!("{reason}")
}

#[cfg(target_os = "macos")]
fn command(node: &Path, root: &Path, dir: &Path, probing: bool) -> Result<Command> {
    let profile = r#"
        (version 1)
        (deny default)
        (import "dyld-support.sb")
        (allow sysctl-read file-read-metadata)
        (allow file-map-executable file-read* (literal (param "NODE"))
            (subpath (param "SDK")) (subpath "/System/Library") (subpath "/usr/lib")
            (subpath "/private/etc/ssl") (literal "/private/etc/resolv.conf")
            (literal "/private/etc/hosts") (literal "/dev/urandom") (literal "/dev/null"))
        (allow file-read* file-write* (subpath (param "WORK")))
        (allow process-exec (literal (param "NODE")))
        (allow mach-lookup (global-name "com.apple.SystemConfiguration.configd")
                           (global-name "com.apple.system.opendirectoryd.libinfo")
                           (global-name "com.apple.system.notification_center"))
        (allow signal (target self))
    "#;
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.arg("-D")
        .arg(format!("NODE={}", node.display()))
        .arg("-D")
        .arg(format!("SDK={}", root.display()))
        .arg("-D")
        .arg(format!("WORK={}", dir.display()))
        .arg("-p")
        .arg(if probing {
            profile.to_owned()
        } else {
            format!("{profile}\n(allow network-outbound)")
        })
        .arg(node);
    // The SDK loads the native parsers lazily on the first send. A model
    // list or a JS-only probe can succeed on a hardened macOS runtime that
    // will refuse those modules. Check the pinned SDK in the offline sandbox
    // before handing the adapter credentials or dispatching a live request.
    if probing {
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "x64",
            _ => bail!("unsupported Cursor SDK architecture"),
        };
        let vendor = root.join(format!("node_modules/@cursor/sdk-darwin-{arch}/vendor"));
        for parser in ["tree-sitter", "tree-sitter-bash"] {
            cmd.arg("--require")
                .arg(vendor.join(parser).join("binding.node"));
        }
    }
    cmd.arg(root.join("dist/main.js"));
    Ok(cmd)
}
#[cfg(target_os = "linux")]
fn command(node: &Path, root: &Path, _dir: &Path, probing: bool) -> Result<Command> {
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.arg("--unshare-all");
    if !probing {
        cmd.arg("--share-net");
    }
    cmd.args([
        "--new-session",
        "--die-with-parent",
        "--cap-drop",
        "ALL",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
    ]);
    for lib in [
        "/usr/lib",
        "/usr/lib64",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/ssl/certs",
        "/etc/nsswitch.conf",
        "/etc/hosts",
        "/etc/resolv.conf",
    ] {
        if Path::new(lib).exists() {
            cmd.args(["--ro-bind", lib, lib]);
        }
    }
    cmd.arg("--ro-bind")
        .arg(root)
        .arg("/adapter")
        .arg("--ro-bind")
        .arg(node)
        .arg("/node")
        .args([
            "--setenv",
            "HOME",
            "/tmp",
            "--setenv",
            "TMPDIR",
            "/tmp",
            "--chdir",
            "/tmp",
            "--",
            "/node",
            "/adapter/dist/main.js",
        ]);
    Ok(cmd)
}
fn start(node: &Path, root: &Path, dir: &Path, probing: bool) -> Result<Command> {
    ensure!(installed(root), "missing Cursor adapter");
    check_runtime(node, root)?;
    let root = root.canonicalize()?;
    let mut cmd = command(&node.canonicalize()?, &root, &dir.canonicalize()?, probing)?;
    stdio(&mut cmd, dir);
    Ok(cmd)
}
// Verify the SDK with the same file restrictions, networking disabled. A Node
// binary can be executable on the host yet require inaccessible libraries.
// This exchange uses an empty home, no key, no model and no project data.
async fn probe(node: &Path, adapter: &Path) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut process = start(node, adapter, dir.path(), true)?
        .arg("--probe")
        .stdin(Stdio::null())
        .spawn()?;
    let mut reply = vec![];
    process
        .stdout
        .take()
        .context("missing SDK output")?
        .take(4097)
        .read_to_end(&mut reply)
        .await?;
    ensure!(
        reply.len() <= 4096 && process.wait().await?.success(),
        "Cursor SDK probe failed"
    );
    let data: Value = serde_json::from_slice(&reply)?;
    ensure!(
        data == json!({"version":1,"sdk":"@cursor/sdk","tools":[]}),
        "unsupported Cursor adapter response"
    );
    Ok(())
}

async fn select(adapter: &Path, candidates: &[&Path]) -> Result<Endpoint> {
    ensure!(
        installed(adapter),
        "install the versioned Cursor adapter on this device first"
    );
    let mut found = false;
    for &node in candidates {
        if !executable(node) {
            continue;
        }
        found = true;
        if matches!(
            timeout(Duration::from_secs(6), probe(node, adapter)).await,
            Ok(Ok(()))
        ) {
            return Ok(Endpoint::Cursor {
                node: node.into(),
                adapter: adapter.into(),
            });
        }
    }
    ensure!(
        found,
        "install Node.js 22.13 or newer for the Cursor adapter"
    );
    bail!(
        "Cursor SDK could not start inside the provider sandbox. Check the adapter and install a standalone Node.js 22.13 or newer"
    )
}

impl Endpoint {
    /// Inspect the optional adapter and a known Node executable without
    /// opening a credential, running a program or initializing a profile.
    pub fn cursor_files(adapter: &Path) -> (bool, bool) {
        (
            installed(adapter),
            private_node(adapter).is_some()
                || runtimes().iter().any(|file| executable(Path::new(file))),
        )
    }

    /// Only consider known local installations, never executables found in
    /// a checkout or on a project-supplied PATH.
    pub async fn cursor(adapter: &Path) -> Result<Self> {
        let standalone = private_node(adapter);
        let candidates: Vec<_> = standalone
            .as_deref()
            .into_iter()
            .chain(runtimes().iter().map(Path::new))
            .collect();
        select(adapter, &candidates).await
    }
}
fn verify_owner(frame: &Value, check: Option<&LoginCheck>, required: bool) -> Result<bool> {
    check_frame(frame)?;
    ensure!(frame["version"] == 1, "unsupported Cursor account response");
    if frame["owner"].is_null() {
        ensure!(
            !required,
            "a verified personal Cursor SDK login and current adapter are required for included work"
        );
        if let Some(check) = check {
            check(None)?;
        }
        return Ok(false);
    }
    let owner = frame["owner"]
        .as_u64()
        .filter(|id| (1..=9_007_199_254_740_991).contains(id))
        .context("invalid Cursor account response")?;
    if let Some(check) = check {
        check(Some(&owner.to_string()))?;
    }
    Ok(true)
}

// Keep discovery separate from model requests. Use the same borrowed key for
// the account check and dispatch, including after a keychain rotation.
async fn read_account(
    node: &Path,
    root: &Path,
    key: &str,
    operation: &'static str,
) -> Result<Value> {
    let dir = tempfile::tempdir()?;
    let mut process = start(node, root, dir.path(), false)?.spawn()?;
    send(
        &mut process,
        &CatalogRequest {
            version: 1,
            operation,
            key,
        },
    )
    .await?;
    let mut reader = BufReader::new(process.stdout.take().unwrap());
    recv(&mut reader).await
}
fn fixed_model(id: &str) -> Option<AvailableModel> {
    if matches!(
        id.to_ascii_lowercase().as_str(),
        "auto" | "auto-smart" | "default"
    ) {
        return None;
    }
    AvailableModel::new(id, false, 16384)
}

fn verify_selection(frame: &Value, model: &str) -> Result<()> {
    ensure!(
        frame["catalog"] == "fixed-v1",
        "update the Kithrail Cursor adapter to verify standard-mode selections"
    );
    let ids = frame["models"]
        .as_array()
        .context("missing Cursor model list")?;
    ensure!(
        fixed_model(model).is_some()
            && ids.iter().filter(|id| id.as_str() == Some(model)).count() == 1,
        "the requested fixed Cursor model is no longer available in standard mode. Refresh the model list"
    );
    Ok(())
}

pub(super) async fn catalog(
    node: &Path,
    root: &Path,
    alias: &str,
    login: Option<&LoginCheck>,
) -> Result<(Vec<AvailableModel>, CursorAccount)> {
    let secret = kithrail_identity::vault_get(alias)?;
    let credential = access::Credential::parse(&secret)?;
    let frame = read_account(node, root, credential.usable(now(), None)?, "models").await?;
    let expires_at = credential.expires_at;
    drop(secret);
    let personal = verify_owner(&frame, login, expires_at.is_some())?;
    let models = frame["models"]
        .as_array()
        .context("missing Cursor model list")?
        .iter()
        .filter_map(|v| fixed_model(v.as_str()?))
        .collect();
    Ok((
        models,
        CursorAccount {
            personal,
            expires_at,
            binding: None,
        },
    ))
}
// The SDK has an asynchronous cancel API. Signal it via EOF on the
// dedicated authorization pipe and allow a short grace period for cleanup.
// If the SDK stalls, kill_on_drop still reaps the local subprocess.
struct ActiveRun(Option<(Child, tempfile::TempDir)>);
impl Drop for ActiveRun {
    fn drop(&mut self) {
        if let Some((mut process, dir)) = self.0.take() {
            drop(process.stdin.take());
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    let _ = timeout(Duration::from_millis(1200), process.wait()).await;
                    drop(process);
                    drop(dir);
                });
            }
        }
    }
}
pub(super) async fn generate(
    node: &Path,
    root: &Path,
    b: &Binding,
    p: &Prompt,
    dispatch: Dispatch<'_>,
) -> Result<Completion> {
    ensure!(
        !matches!(b.payment, Payment::Included { .. }) || cursor_first_party(&b.model),
        "this Cursor model is outside the included first-party list"
    );
    // An existing assignment may refer to an older Node binary. Never send
    // on it after a runtime or SDK update that broke native module loading.
    timeout(Duration::from_secs(6), probe(node, root))
        .await
        .context("Cursor runtime check timed out")?
        .context("Cursor native module check failed. Reconnect with a standalone Node runtime")?;
    let secret = kithrail_identity::vault_get(&b.alias())?;
    let credential = access::Credential::parse(&secret)?;
    let included = matches!(b.payment, Payment::Included { .. });
    ensure!(
        !included || dispatch.login.is_some(),
        "missing local Cursor account verification"
    );
    // Recheck capability and ownership on the dispatch credential before
    // recording a possible charge or disclosing project data. A saved binding
    // can outlive the model or a change to the account's available variants.
    let frame = timeout(
        Duration::from_secs(30),
        read_account(
            node,
            root,
            credential.usable(now(), Some(&b.payment))?,
            "models",
        ),
    )
    .await
    .context("Cursor account and model check timed out")??;
    verify_owner(&frame, dispatch.login, included)?;
    verify_selection(&frame, &b.model)?;
    let dir = tempfile::tempdir()?;
    let mut process = start(node, root, dir.path(), false)?.spawn()?;
    let s = dispatch
        .send(
            process.stdin.as_mut().context("provider closed")?,
            "cursor",
            &TurnRequest {
                version: 1,
                model: &b.model,
                prompt: p,
                key: credential.usable(now(), Some(&b.payment))?,
            },
        )
        .await?;
    drop(secret);
    let mut reader = BufReader::new(process.stdout.take().unwrap());
    let _run = ActiveRun(Some((process, dir)));
    let mut total = 0;
    loop {
        let frame = recv(&mut reader).await?;
        check_frame(&frame)?;
        if let Some(delta) = frame["delta"].as_str() {
            total += delta.len();
            ensure!(total <= 1_048_576, "oversized response");
            s(Update::Text {
                delta: delta.to_owned(),
            });
        } else {
            return Ok(serde_json::from_value(frame)?);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dispatch_requires_a_unique_fixed_standard_model_on_the_current_account() -> Result<()> {
        let mut frame = json!({"version":1,"owner":41,"models":["city"]});
        assert!(verify_selection(&frame, "city").is_err());
        frame["catalog"] = json!("fixed-v1");
        verify_selection(&frame, "city")?;
        assert!(verify_selection(&frame, "City").is_err());
        for id in ["auto", "AuTo-SMaRT", "default", "", "bad model"] {
            frame["models"] = json!([id]);
            assert!(verify_selection(&frame, id).is_err());
        }
        for ids in [json!(null), json!(["city", "city"]), json!(["different"])] {
            frame["models"] = ids;
            assert!(verify_selection(&frame, "city").is_err());
        }
        assert!(
            check_frame(&json!({"error":37,"detail":"private"}))
                .unwrap_err()
                .to_string()
                .ends_with("inconsistent usage receipt")
        );
        Ok(())
    }

    #[test]
    fn identity_check_binds_only_the_provider_user_and_never_a_service_key() -> Result<()> {
        let check: LoginCheck = Arc::new(|id| {
            ensure!(id == Some("125"), "wrong account");
            Ok(())
        });
        for owner in [
            json!(true),
            json!(-1),
            json!(0),
            json!(1.5),
            json!(9_007_199_254_740_992u64),
            json!("125"),
            Value::Null,
            json!(26),
        ] {
            assert!(verify_owner(&json!({"version":1,"owner":owner}), Some(&check), true).is_err());
        }
        assert!(verify_owner(
            &json!({"version":1,"owner":125}),
            Some(&check),
            true
        )?);
        assert!(!verify_owner(&json!({"version":1}), None, false)?);
        assert!(verify_owner(&json!({"version":1}), Some(&check), false).is_err());
        Ok(())
    }
    #[test]
    fn diagnostics_use_fixed_categories_and_never_echo_provider_data() {
        for code in [
            json!(null),
            json!({"detail":"private"}),
            json!("private"),
            json!(900),
        ] {
            let frame = json!({"error":code,"delta":"private"});
            assert_eq!(
                check_frame(&frame).unwrap_err().to_string(),
                "Cursor run failed"
            );
        }
        let reason = check_frame(&json!({"error":31,"detail":"private"}))
            .unwrap_err()
            .to_string();
        assert!(reason.contains("unexpected tools") && !reason.contains("private"));
        assert!(check_frame(&json!({"delta":"text"})).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn private_runtime_rejects_special_permission_bits() {
        // Filesystems may strip these bits on write. Exercise the mode
        // check directly instead of making a set-ID executable on disk.
        for mode in [0o4700, 0o2700, 0o1500] {
            assert!(!private_executable_mode(mode));
        }
    }
    #[cfg(windows)]
    #[test]
    fn no_windows_adapter_can_launch_without_a_sandbox() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("node.exe");
        std::fs::write(&path, b"test file only")?;
        assert!(!executable(&path));
        assert!(private_node(dir.path()).is_none());
        for probing in [true, false] {
            assert!(command(&path, dir.path(), dir.path(), probing).is_err());
        }
        Ok(())
    }
    #[cfg(unix)]
    #[test]
    fn private_runtime_requires_owner_only_access_and_no_links() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("adapters");
        let adapter = root.join("cursor");
        let bin = root.join("cursor-node/bin");
        let exe = bin.join("node");
        std::fs::create_dir_all(&bin)?;
        std::fs::create_dir(&adapter)?;
        for dir in [
            root.as_path(),
            adapter.as_path(),
            bin.parent().unwrap(),
            bin.as_path(),
        ] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        assert_eq!(private_node(&adapter), None);
        std::fs::write(&exe, "fixture")?;
        for mode in [0o600, 0o755, 0o100, 0o710] {
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(mode))?;
            assert!(check_runtime(&exe, &adapter).is_err(), "mode {mode:o}");
        }
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o500))?;
        check_runtime(&exe, &adapter)?;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700))?;
        assert_eq!(private_node(&adapter), Some(exe.clone()));
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
        assert_eq!(private_node(&adapter), None);
        assert!(check_runtime(&exe, &adapter).is_err());
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700))?;
        let other = tmp.path().join("other");
        std::fs::hard_link(&exe, &other)?;
        assert_eq!(private_node(&adapter), None);
        std::fs::remove_file(&exe)?;
        std::os::unix::fs::symlink(other, &exe)?;
        assert_eq!(private_node(&adapter), None);
        assert!(check_runtime(&exe, &adapter).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn only_an_account_operation_requests_outbound_access() -> Result<()> {
        let path = Path::new("/unused");
        let network = if cfg!(target_os = "macos") {
            "network-outbound"
        } else {
            "--share-net"
        };
        for probing in [true, false] {
            let cmd = command(path, path, path, probing)?;
            assert_eq!(
                cmd.as_std()
                    .get_args()
                    .any(|arg| arg.to_string_lossy().contains(network)),
                !probing
            );
            #[cfg(target_os = "macos")]
            for parser in ["tree-sitter", "tree-sitter-bash"] {
                assert_eq!(
                    cmd.as_std()
                        .get_args()
                        .any(|arg| Path::new(arg).ends_with(format!("{parser}/binding.node"))),
                    probing
                );
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn missing_and_linked_adapters_never_run() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("sdk");
        let link = dir.path().join("other");
        assert!(Endpoint::cursor(&root).await.is_err());
        std::fs::create_dir_all(root.join("dist"))?;
        std::fs::write(root.join("dist/main.js"), "")?;
        assert!(!Endpoint::cursor_files(&root).0);
        std::fs::create_dir_all(root.join("node_modules/@cursor/sdk"))?;
        std::fs::write(root.join("node_modules/@cursor/sdk/package.json"), "{}")?;
        std::fs::write(root.join("dist/turn.js"), "")?;
        assert!(Endpoint::cursor_files(&root).0);
        std::os::unix::fs::symlink(&root, &link)?;
        assert!(!Endpoint::cursor_files(&link).0);
        assert!(Endpoint::cursor(&link).await.is_err());
        assert!(select(&root, &[Path::new("node")]).await.is_err());
        std::fs::remove_file(root.join("dist/turn.js"))?;
        std::os::unix::fs::symlink(root.join("dist/main.js"), root.join("dist/turn.js"))?;
        assert!(!Endpoint::cursor_files(&root).0);
        assert!(Endpoint::cursor(&root).await.is_err());
        Ok(())
    }
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires installed Cursor sidecar and Node, no login"]
    async fn probe_sdk_in_sandbox() -> Result<()> {
        let node = PathBuf::from(std::env::var("KITHRAIL_NODE")?);
        let root = PathBuf::from(std::env::var("KITHRAIL_CURSOR")?);
        // An executable that exits successfully but cannot load the adapter
        // must never receive credentials or prevent a later valid selection.
        let empty = Path::new("/usr/bin/true");
        assert!(select(&root, &[empty]).await.is_err());
        let selected = select(&root, &[empty, &node]).await?;
        let temp = tempfile::tempdir()?;
        access::probe_login(&node, &root, temp.path()).await?;
        assert!(
            matches!(selected,Endpoint::Cursor{node: chosen,adapter} if chosen==node && adapter==root)
        );
        if private_node(&root).as_ref() == Some(&node) {
            assert!(
                matches!(Endpoint::cursor(&root).await?, Endpoint::Cursor {node: chosen,adapter} if chosen==node && adapter==root)
            );
        }
        Ok(())
    }
}
