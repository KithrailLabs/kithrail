//! The renderer can nominate a local GitHub App and request an inspection.
//! Only native code can construct, retain and present an inspected grant.
//! A successful read never implies permission for the daemon to write.
use super::{
    consent::{Prompt, Review, present},
    provider_key::write_new_key,
};
use anyhow::{Context, Result, ensure};
use kithrail_protocol::{home, rpc};
use serde::Deserialize;
use serde_json::{Value, json};
#[cfg(unix)]
use std::{
    fs::OpenOptions,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};
use std::{
    io::Read,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const LIFETIME: Duration = Duration::from_secs(300);
static INSPECTION: Mutex<Option<Inspection>> = Mutex::new(None);

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    project: String,
    state: String,
    action: Action,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Mode {
        enabled: bool,
    },
    Policy {
        enabled: bool,
    },
    Key {
        app_id: u64,
        installation_id: u64,
    },
    Inspect {
        app_id: u64,
        installation_id: u64,
        hours: u16,
    },
    Enable {
        approval: String,
    },
}

struct Inspection {
    state: String,
    received: Instant,
    data: Value,
}

fn valid_hex(s: &str, length: usize) -> bool {
    s.len() == length
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn number(id: u64) -> Result<u64> {
    ensure!(
        (1..=9_007_199_254_740_991).contains(&id),
        "Enter a positive numeric GitHub ID"
    );
    Ok(id)
}

fn display(label: &str) -> String {
    label
        .chars()
        .flat_map(|ch| {
            if ch == ' ' || (ch.is_ascii_graphic() && !matches!(ch, '\\' | '"')) {
                ch.to_string().chars().collect::<Vec<_>>()
            } else {
                ch.escape_default().collect()
            }
        })
        .collect()
}

fn target(branch: &Value) -> Result<String> {
    let field = |key: &str| branch[key].as_str().context("Missing publication target");
    let remote = display(field("remote")?);
    let name = display(field("branch")?);
    let sha = field("revision")?;
    ensure!(
        valid_hex(sha, 40) && !remote.is_empty() && !name.is_empty(),
        "Review the pinned commit first"
    );
    Ok(format!("\"{remote}\" → \"{name}\" at {sha}"))
}

fn validate_change(change: &Change, current: &Value) -> Result<()> {
    ensure!(
        valid_hex(&change.project, 32)
            && valid_hex(&change.state, 64)
            && current["project"] == change.project
            && current["state"] == change.state
            && current["node"].as_str().is_some_and(|n| valid_hex(n, 64))
            && current["node"] == current["publisher"]
            && current["designated_here"] == true,
        "Refresh this project on its designated publisher"
    );
    ensure!(
        current["local"].is_null(),
        "Withdraw the previous local grant first"
    );
    ensure!(
        current["branches"]
            .as_array()
            .is_some_and(|v| !v.is_empty() && v.len() <= 100),
        "Select a repository project with mandatory checks"
    );
    Ok(())
}

fn inspection_detail(data: &Value, current: &Value, approval: &str, now: u64) -> Result<String> {
    let scope = &data["scope"];
    ensure!(
        valid_hex(approval, 64)
            && data["verified"] == true
            && data["read_only_inspection"] == true
            && data["installed"] == false
            && data["eligible"] == true
            && data["approval"] == approval
            && scope["node"] == current["node"]
            && scope["project"] == current["project"]
            && current["project_enabled"] == true
            && current["policy_enabled"] == true
            && current["paused"] == false
            && current["enrolled"] == true,
        "Review the current App, policy and project inputs again"
    );
    let app = number(scope["app_id"].as_u64().unwrap_or(0))?;
    let installation = number(scope["installation_id"].as_u64().unwrap_or(0))?;
    let expiry = scope["expires"].as_u64().context("Missing expiration")?;
    let seconds = expiry.saturating_sub(now);
    ensure!(
        (1..=168 * 3600).contains(&seconds),
        "Inspect again for a fresh expiration"
    );
    let mut detail = format!(
        "App {app} · Installation {installation} · Expires in {} minutes\n",
        seconds.div_ceil(60)
    );
    let repos = scope["repositories"]
        .as_object()
        .context("No repositories inspected")?;
    let branches = current["branches"]
        .as_array()
        .context("No branches selected")?;
    ensure!(
        !branches.is_empty() && repos.len() == branches.len(),
        "Publication targets changed"
    );
    for branch in branches {
        let name = branch["name"].as_str().context("No repository name")?;
        let repo = &repos.get(name).context("Unknown repository")?;
        let sha = data["remote_revisions"][name]
            .as_str()
            .context("No remote revision")?;
        ensure!(
            repo["remote"] == branch["remote"]
                && repo["branch"] == branch["branch"]
                && data["revisions"][name] == branch["revision"]
                && valid_hex(sha, 40)
                && (sha == branch["revision"] || current["outstanding"].is_object()),
            "Publication targets changed"
        );
        let visibility = repo["visibility"].as_str().context("Unknown visibility")?;
        ensure!(
            matches!(visibility, "public" | "private" | "internal"),
            "Unknown visibility"
        );
        let id = number(repo["repository_id"].as_u64().unwrap_or(0))?;
        detail.push_str(&format!("\n{} · {visibility} · ID {id}\n", target(branch)?));
        if branch["revision"] != sha {
            detail.push_str(&format!("Partial publication · live tip {sha}\n"));
        }
        let checks = repo["checks"]
            .as_object()
            .filter(|v| !v.is_empty())
            .context("Missing required checks")?;
        for (check, producer) in checks {
            let id = number(producer.as_u64().unwrap_or(0))?;
            detail.push_str(&format!("Require \"{}\" from App {id}\n", display(check)));
        }
    }
    detail.push_str("\nAllow this computer to create branches, open pull requests and merge approved work automatically. Public branches and pull requests are visible to everyone before merge. This also covers future accepted changes in this project until expiry or withdrawal.");
    Ok(detail)
}

impl Change {
    fn prepare(&self, current: &Value, cache: &mut Option<Inspection>, now: u64) -> Result<Review> {
        validate_change(self, current)?;
        // Single use. A failed approval, a cancellation or any new setup
        // action requires another read before GitHub access can be granted.
        let previous = cache.take();
        let project = &self.project;
        let state = &self.state;
        let branches = current["branches"]
            .as_array()
            .context("Missing branch targets")?;
        let targets = branches
            .iter()
            .map(target)
            .collect::<Result<Vec<_>>>()?
            .join("\n");
        let (title, detail, button, request) = match &self.action {
            Action::Mode { enabled } | Action::Policy { enabled } => {
                ensure!(
                    current["owner"] == current["node"] && current["outstanding"].is_null(),
                    "Use the owner device after all publications are reconciled"
                );
                if matches!(self.action, Action::Mode { .. }) {
                    ensure!(
                        current["project_enabled"] == !*enabled
                            && current["policy_enabled"] == false,
                        "Disable the publisher policy before changing project mode"
                    );
                    (
                        if *enabled {
                            "Prepare the project for publication?"
                        } else {
                            "Return the project to proposals only?"
                        },
                        format!(
                            "{targets}\n\nThis revises the shared project specification and invalidates prior work approvals. Review local inputs again, re-share snapshots and re-enable any issue intake. This step grants no GitHub access."
                        ),
                        "Revise project",
                        json!({"op":"publication_mode","project":project,"state":state,"enabled":enabled}),
                    )
                } else {
                    ensure!(
                        current["policy_enabled"] == !*enabled
                            && (!*enabled || current["project_enabled"] == true),
                        "Check the current project publication mode"
                    );
                    (
                        if *enabled {
                            "Authorize this publisher in the signed policy?"
                        } else {
                            "Disable the publisher in the signed policy?"
                        },
                        format!(
                            "{targets}\n\nSign a new project policy for this computer. Peers apply it when they synchronize. Enabling publication still requires a separate local App grant. Existing pull requests and merges are unchanged."
                        ),
                        "Sign policy",
                        json!({"op":"authority","project":project,"state":state,"publisher":current["node"],"enabled":enabled}),
                    )
                }
            }
            Action::Key {
                app_id,
                installation_id,
            } => (
                "Add a private GitHub App key?",
                format!(
                    "App {} · Installation {}\n{targets}\n\nChoose the original PEM file for this project’s GitHub App. Kithrail stores the key in your operating system credential store. A key can sign for other installations of the same App. Use a dedicated App with access only to the approved repositories. The original file remains in place.",
                    number(*app_id)?,
                    number(*installation_id)?
                ),
                "Choose PEM file",
                Value::Null,
            ),
            Action::Inspect {
                app_id,
                installation_id,
                hours,
            } => {
                ensure!(
                    current["enrolled"] == true && (1..=168).contains(hours),
                    "Review local project access and choose 1 to 168 hours"
                );
                let expires = now
                    .checked_add(u64::from(*hours) * 3600)
                    .context("Invalid expiration")?;
                (
                    "Inspect GitHub with read-only access?",
                    format!(
                        "App {} · Installation {}\n{targets}\n\nRequest short-lived read access to verify repository IDs, visibility, strict checks, their source Apps and live commits. Kithrail proposes a {hours}-hour grant for separate confirmation. This inspection cannot publish work.",
                        number(*app_id)?,
                        number(*installation_id)?
                    ),
                    "Inspect GitHub",
                    json!({"op":"discover_publisher","project":project,"state":state,
                        "app":{"app_id":app_id,"installation_id":installation_id,"expires":expires}}),
                )
            }
            Action::Enable { approval } => {
                let cached = previous
                    .filter(|v| v.state == *state && v.received.elapsed() < LIFETIME)
                    .context("Inspect GitHub again before approving")?;
                (
                    "Enable automatic GitHub publication?",
                    inspection_detail(&cached.data, current, approval, now)?,
                    "Allow automatic merges",
                    json!({"op":"inspect_publisher","enrollment":cached.data["scope"],"approval":approval}),
                )
            }
        };
        let detail = format!(
            "Project {project} · This device {}\n{detail}",
            current["node"].as_str().unwrap_or_default()
        );
        ensure!(
            detail.len() <= 1940,
            "This scope is too large for the native confirmation. Review the complete grant with kithraild publisher instead."
        );
        Ok(Review {
            title: title.into(),
            detail,
            button,
            request,
        })
    }
}

fn publication(project: &str) -> Result<Value> {
    ensure!(valid_hex(project, 32), "Choose an existing project");
    rpc(&home(), &json!({"op":"publisher","project":project}))
}

fn read_pem(path: &Path) -> Result<Zeroizing<String>> {
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pem")),
        "Select a GitHub App private key in PEM format"
    );
    #[cfg(windows)]
    let file = kithrail_windows::read_private(path)
        .context("Select a PEM file accessible only to your Windows account")?;
    #[cfg(unix)]
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .context("Open the original private key file directly")?;
    let meta = file.metadata()?;
    #[cfg(windows)]
    ensure!(
        (1..=65536).contains(&meta.len()),
        "Select a PEM file under 64 KiB"
    );
    #[cfg(unix)]
    // SAFETY: geteuid takes no arguments and has no preconditions.
    ensure!(
        meta.is_file()
            && meta.uid() == unsafe { libc::geteuid() }
            && meta.mode() & 0o022 == 0
            && meta.nlink() == 1
            && (1..=65536).contains(&meta.len()),
        "Select an original, privately owned PEM file under 64 KiB"
    );
    let mut pem = Zeroizing::new(String::with_capacity(65537));
    file.take(65537)
        .read_to_string(&mut pem)
        .context("Expected a PEM key")?;
    let mut lines = pem.trim().lines();
    let kind = lines
        .next()
        .and_then(|line| line.strip_prefix("-----BEGIN "))
        .and_then(|line| line.strip_suffix("-----"))
        .filter(|label| matches!(*label, "RSA PRIVATE KEY" | "PRIVATE KEY"))
        .context("Select the private key downloaded for this GitHub App")?;
    let end = format!("-----END {kind}-----");
    ensure!(
        pem.len() <= 65536
            && lines.next_back() == Some(end.as_str())
            && lines.clone().next().is_some()
            && lines.all(|line| !line.is_empty()
                && line
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))),
        "Select a single complete private key in PEM format"
    );
    Ok(pem)
}

fn check_unused(settings: &Value, app: u64, install: u64) -> Result<()> {
    let projects = settings["projects"]
        .as_object()
        .context("Could not check current publisher grants")?;
    ensure!(
        !projects
            .values()
            .any(|p| p["publication"]["app_id"] == app
                && p["publication"]["installation_id"] == install),
        "Withdraw the previous grant for this App installation before adding a key"
    );
    Ok(())
}

fn add_key(change: &Change, path: &Path, started: Instant) -> Result<()> {
    let Action::Key {
        app_id,
        installation_id,
    } = change.action
    else {
        anyhow::bail!("Select a GitHub App key first")
    };
    let key = read_pem(path)?;
    validate_change(change, &publication(&change.project)?)?;
    check_unused(
        &rpc(&home(), &json!({"op":"settings"}))?,
        app_id,
        installation_id,
    )?;
    ensure!(started.elapsed() < LIFETIME, "Key review expired");
    write_new_key(&format!("github/{app_id}/{installation_id}"), key)
}

fn prepare(change: Change) -> Result<Review> {
    let current = publication(&change.project)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut cache = INSPECTION
        .lock()
        .map_err(|_| anyhow::anyhow!("Inspection unavailable"))?;
    change.prepare(&current, &mut cache, now)
}

fn apply(change: Change, request: Value, started: Instant) -> Result<Value> {
    ensure!(
        started.elapsed() < LIFETIME,
        "Review expired. Inspect the current project again."
    );
    // The daemon checks the exact project state, assignment, live tips
    // and approval digest again before committing an authority change.
    validate_change(&change, &publication(&change.project)?)?;
    let result = rpc(&home(), &request)?;
    match change.action {
        Action::Inspect { .. } => {
            ensure!(
                result["verified"] == true
                    && result["installed"] == false
                    && result["read_only_inspection"] == true,
                "Incomplete GitHub inspection"
            );
            if result["eligible"] == true {
                *INSPECTION
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Inspection unavailable"))? = Some(Inspection {
                    state: change.state,
                    received: Instant::now(),
                    data: result.clone(),
                });
            }
            Ok(result)
        }
        Action::Enable { .. } => {
            ensure!(
                result["installed"] == true,
                "Grant unavailable. Refresh the publisher details."
            );
            Ok(json!({"installed":true}))
        }
        _ => Ok(json!({"changed":true})),
    }
}

#[tauri::command]
pub async fn review_publication(
    window: tauri::WebviewWindow,
    change: Change,
) -> Result<Value, String> {
    if super::verifying() || window.label() != "main" {
        return Err("Publisher review unavailable".into());
    }
    let _prompt = Prompt::claim().map_err(|e| e.to_string())?;
    let started = Instant::now();
    let input = change.clone();
    let review = tokio::task::spawn_blocking(move || prepare(input))
        .await
        .map_err(|_| "Could not prepare publisher review")?
        .map_err(|e| e.to_string())?;
    let Some(request) = present(&window, review).await? else {
        return Ok(Value::Null);
    };
    if matches!(change.action, Action::Key { .. }) {
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_parent(&window)
            .set_title("Choose the GitHub App private key")
            .add_filter("PEM", &["pem"])
            .pick_file()
            .await
        else {
            return Ok(Value::Null);
        };
        return tokio::task::spawn_blocking(move || add_key(&change, file.path(), started))
            .await
            .map_err(|_| "Could not add the GitHub App key")?
            .map(|()| json!({"created":true}))
            .map_err(|e| e.to_string());
    }
    tokio::task::spawn_blocking(move || apply(change, request, started))
        .await
        .map_err(|_| "Publisher review interrupted. Check the project before retrying.")?
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Value, Change, Option<Inspection>) {
        let project = "a".repeat(32);
        let node = "b".repeat(64);
        let state = "c".repeat(64);
        let sha = "d".repeat(40);
        let approval = "e".repeat(64);
        let current = json!({"project":project,"state":state,"node":node,"publisher":node,
            "owner":node,"designated_here":true,"enrolled":true,"policy_enabled":true,
            "project_enabled":true,"paused":false,"local":null,"outstanding":null,
            "branches":[{"name":"engine","remote":"org/engine","branch":"main","revision":sha}]});
        let data = json!({"approval":approval,"verified":true,"installed":false,
            "read_only_inspection":true,"eligible":true,"scope":{"project":project,"node":node,
            "app_id":22,"installation_id":33,"expires":3700,
            "repositories":{"engine":{"remote":"org/engine","branch":"main","visibility":"public",
            "repository_id":1123,"checks":{"CI / build":987}}}},
            "revisions":{"engine":sha},"remote_revisions":{"engine":sha}});
        let cache = Inspection {
            state: state.clone(),
            received: Instant::now(),
            data,
        };
        (
            current,
            Change {
                project,
                state,
                action: Action::Enable { approval },
            },
            Some(cache),
        )
    }

    #[test]
    fn grant_requires_single_use_native_scope_and_current_targets() -> Result<()> {
        let (info, change, mut cache) = fixture();
        let review = change.prepare(&info, &mut cache, 100)?;
        assert!(
            review.detail.contains("org/engine")
                && review.detail.contains("CI / build")
                && review.detail.contains("public")
                && review.detail.contains("987")
        );
        assert_eq!(review.request["op"], "inspect_publisher");
        assert_eq!(review.request["enrollment"]["installation_id"], 33);
        assert!(change.prepare(&info, &mut cache, 100).is_err());
        for i in 0..10 {
            let (mut info, mut change, mut cache) = fixture();
            let cached = cache.as_mut().unwrap();
            match i {
                0 => info["node"] = json!("f".repeat(64)),
                1 => info["state"] = json!("f".repeat(64)),
                2 => info["branches"][0]["branch"] = json!("other"),
                3 => info["paused"] = json!(true),
                4 => {
                    change.action = Action::Enable {
                        approval: "1".repeat(64),
                    }
                }
                5 => cached.received -= LIFETIME,
                6 => cached.data["scope"]["expires"] = json!(100),
                7 => cached.data["scope"]["repositories"]["engine"]["checks"] = json!({}),
                8 => info["local"] = json!({}),
                _ => cached.data["remote_revisions"]["engine"] = json!("f".repeat(40)),
            }
            assert!(
                change.prepare(&info, &mut cache, 100).is_err(),
                "unsafe grant case {i}"
            );
        }
        Ok(())
    }

    #[test]
    fn inspection_cannot_sign_policy_or_nominate_a_different_machine() -> Result<()> {
        let (mut info, mut change, mut cache) = fixture();
        change.action = Action::Inspect {
            app_id: 22,
            installation_id: 33,
            hours: 2,
        };
        let review = change.prepare(&info, &mut cache, 100)?;
        assert!(cache.is_none());
        assert_eq!(review.request["op"], "discover_publisher");
        assert_eq!(review.request["app"]["expires"], 7300);
        assert!(review.request.get("approval").is_none());
        change.action = Action::Policy { enabled: false };
        let policy = change.prepare(&info, &mut cache, 100)?;
        assert_eq!(policy.request["op"], "authority");
        assert_eq!(policy.request["publisher"], info["node"]);
        info["owner"] = json!("f".repeat(64));
        assert!(change.prepare(&info, &mut cache, 100).is_err());
        change.action = Action::Mode { enabled: false };
        info["policy_enabled"] = json!(false);
        assert!(change.prepare(&info, &mut cache, 100).is_err());
        info["owner"] = info["node"].clone();
        assert_eq!(
            change.prepare(&info, &mut cache, 100)?.request["op"],
            "publication_mode"
        );
        assert!(
            serde_json::from_value::<Change>(json!({"project":change.project,"state":change.state,
            "action":{"operation":"enable","approval":"a".repeat(64),"enrollment":{}}}))
            .is_err()
        );
        assert!(
            serde_json::from_value::<Action>(json!({"operation":"key","app_id":22,
            "installation_id":33,"path":"/elsewhere"}))
            .is_err()
        );
        for op in [
            "discover_publisher",
            "inspect_publisher",
            "authority",
            "publication_mode",
            "configure",
            "authorize_provider",
            "settle",
            "credential",
        ] {
            assert!(serde_json::from_value::<super::super::Request>(json!({"op":op})).is_err());
        }
        assert!(!display("test\n\u{202e}").contains(['\n', '\u{202e}']));
        Ok(())
    }

    #[test]
    fn app_keys_cannot_replace_an_active_grant_or_follow_file_links() -> Result<()> {
        use std::fs;
        let root = tempfile::tempdir()?;
        let path = root.path().join("app.pem");
        let link = root.path().join("link.pem");
        #[cfg(windows)]
        drop(kithrail_windows::create_file(&path)?);
        // Exercise file handling with a harmless placeholder payload.
        // The credential helper independently parses the actual key.
        let envelope =
            |label: &str| format!("-----BEGIN {label}-----\nc2FtcGxl\n-----END {label}-----\n");
        let sample = envelope("PRIVATE KEY");
        for invalid in [
            sample.lines().next().unwrap().to_owned(),
            envelope("CERTIFICATE"),
            sample.repeat(2),
            sample.replace("END PRIVATE", "END RSA PRIVATE"),
        ] {
            fs::write(&path, invalid)?;
            assert!(read_pem(&path).is_err());
        }
        for kind in ["PRIVATE KEY", "RSA PRIVATE KEY"] {
            fs::write(&path, envelope(kind))?;
            assert!(read_pem(&path).is_ok());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&path, &link)?;
        #[cfg(windows)]
        fs::hard_link(&path, &link)?;
        assert!(read_pem(&link).is_err());
        fs::remove_file(&link)?;
        fs::write(&path, "x".repeat(65537))?;
        assert!(read_pem(&path).is_err());
        assert!(
            check_unused(
                &json!({"projects":{"a":{"publication":{"app_id":22,"installation_id":33}}}}),
                22,
                33
            )
            .is_err()
        );
        check_unused(&json!({"projects":{"a":{"publication":null}}}), 22, 33)?;
        Ok(())
    }
}
