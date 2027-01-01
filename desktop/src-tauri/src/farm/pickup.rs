//! Public task pickup is device-wide. Only a read or an unconditional
//! pause can originate in the webview. Never forward the signed policy.
use super::{exchange, hold_digest, identifier};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Status,
    Pause,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Volunteer,
    Reward,
    Funded,
}

#[derive(Deserialize, Serialize)]
struct Rules {
    publishers: Vec<String>,
    languages: Vec<String>,
    licenses: Vec<String>,
    binding: String,
    mode: Mode,
    scheduler: Option<String>,
    #[serde(default)]
    watch_permits: bool,
    max_projects: u16,
    #[serde(default = "one_task")]
    max_tasks_per_project: u16,
    max_snapshot_mib: u32,
}

fn one_task() -> u16 {
    1
}

#[derive(Deserialize, Serialize)]
struct Policy {
    version: u16,
    device: String,
    worker: String,
    rules: Rules,
    issued_at: u64,
    expires_at: u64,
}

#[derive(Deserialize, Serialize)]
struct Approved {
    value: Policy,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    AwaitingVerifiedSnapshot,
    Enrolled,
    PermitRequired,
    Disabled,
    Expired,
    Revoked,
}

#[derive(Deserialize, Serialize)]
struct Project {
    project: String,
    listing: String,
    publisher: String,
    objective: String,
    task: String,
    #[serde(default = "one_task")]
    listings_received: u16,
    mode: Mode,
    expires_at: u64,
    status: Stage,
}

#[derive(Deserialize, Serialize)]
pub struct Status {
    enabled: bool,
    paused: bool,
    policy: Option<Approved>,
    projects: Vec<Project>,
}

fn request(action: Action) -> Value {
    json!({"op":"public_work","request":{"action":action}})
}

fn listed_task(p: &Project) -> bool {
    let mut parts = p.task.split('/');
    parts.next() == Some(p.objective.as_str())
        && parts.next().is_some_and(|rev| {
            rev.parse::<u32>()
                .is_ok_and(|n| n > 0 && n.to_string() == rev)
        })
        && parts.next().is_some_and(identifier)
        && parts.next().is_none()
}

// Match Core's public-work terms. A volunteer can pick up directly or
// wait for a separate scheduler. Only the latter can watch an inbox.
fn valid_scheduler(p: &Policy) -> bool {
    let rules = &p.rules;
    match &rules.scheduler {
        None => rules.mode == Mode::Volunteer && !rules.watch_permits,
        Some(signer) => {
            hold_digest(signer) && signer != &p.device && !rules.publishers.contains(signer)
        }
    }
}

fn consistent_stage(row: &Project, status: &Status) -> bool {
    // Old listings remain visible after a new policy or revocation.
    if matches!(
        row.status,
        Stage::Expired | Stage::Revoked | Stage::Disabled
    ) {
        return true;
    }
    let Some(policy) = status.policy.as_ref().map(|p| &p.value) else {
        return false;
    };
    status.enabled
        && policy.rules.mode == row.mode
        && policy.rules.publishers.contains(&row.publisher)
        && row.expires_at > policy.issued_at
        && row.expires_at <= policy.expires_at
        && match row.status {
            Stage::Enrolled => policy.rules.scheduler.is_none(),
            Stage::PermitRequired => policy.rules.scheduler.is_some(),
            Stage::AwaitingVerifiedSnapshot => true,
            _ => false,
        }
}

// Project history survives revocation. Never infer current authority from
// an old listing. Reject incomplete replies rather than reporting "off".
fn display_status(action: Action, reply: Value) -> Option<Status> {
    reply.get("policy")?;
    let status: Status = serde_json::from_value(reply).ok()?;
    if status.projects.len() > 256
        || status.enabled && status.paused
        || matches!(action, Action::Pause)
            && (status.enabled || status.policy.is_some() && !status.paused)
        || status.projects.iter().any(|p| {
            !identifier(&p.project)
                || !identifier(&p.objective)
                || !hold_digest(&p.publisher)
                || !hold_digest(&p.listing)
                || !(1..=32).contains(&p.listings_received)
                || !listed_task(p)
                || !consistent_stage(p, &status)
        })
    {
        return None;
    }
    if let Some(approved) = &status.policy {
        let p = &approved.value;
        let rules = &p.rules;
        if p.version != 1
            || !hold_digest(&p.device)
            || !hold_digest(&p.worker)
            || p.issued_at >= p.expires_at
            || !identifier(&rules.binding)
            || !(1..=32).contains(&rules.publishers.len())
            || !rules
                .publishers
                .iter()
                .all(|s| hold_digest(s) && s != &p.device)
            || !(1..=32).contains(&rules.licenses.len())
            || !rules.licenses.iter().all(|s| identifier(s))
            || !(1..=5).contains(&rules.languages.len())
            || !rules.languages.iter().all(|s| identifier(s))
            || !(1..=32).contains(&rules.max_projects)
            || !(1..=32).contains(&rules.max_tasks_per_project)
            || !(1..=512).contains(&rules.max_snapshot_mib)
            || !valid_scheduler(p)
        {
            return None;
        }
    } else if status.enabled || status.paused {
        return None;
    }
    Some(status)
}

#[tauri::command]
pub async fn public_task_pickup(action: Action) -> Result<Status, String> {
    // Never display raw RPC errors that may contain local paths or payloads.
    exchange(request(action))
        .await
        .ok()
        .and_then(|reply| display_status(action, reply))
        .ok_or_else(|| "Could not confirm public task pickup on this computer".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approved() -> Value {
        json!({
            "enabled":true,"paused":false,"inbox":"private-inbox",
            "policy":{"signature":"private-signature","value":{
                "version":1,"device":"d".repeat(64),"worker":"e".repeat(64),
                "pairing":"private-pairing","nonce":"private-nonce","limits":"private-limits",
                "issued_at":10,"expires_at":3610,
                "rules":{"binding":"local","mode":"volunteer","scheduler":null,
                    "publishers":["a".repeat(64)],"languages":["rust"],"licenses":["MIT"],
                    "max_projects":2,"max_snapshot_mib":16}
            }},
            "projects":[{"project":"demo","listing":"f".repeat(64),"publisher":"a".repeat(64),
                "objective":"goal","task":"goal/1/code","expires_at":3600,
                "mode":"volunteer","status":"enrolled","contact":"private-contact"}]
        })
    }

    #[test]
    fn pickup_exposes_only_status_and_device_wide_pause() {
        for action in ["status", "pause"] {
            let parsed = serde_json::from_value(json!(action)).unwrap();
            assert_eq!(
                request(parsed),
                json!({"op":"public_work","request":{"action":action}})
            );
        }
        for action in [
            "authorize",
            "resume",
            "revoke",
            "receive",
            "binding",
            "issue",
        ] {
            assert!(serde_json::from_value::<Action>(json!(action)).is_err());
        }
        assert!(
            serde_json::from_value::<Action>(json!({"action":"status","project":"other"})).is_err()
        );
        let off = json!({"enabled":false,"paused":false,"policy":null,"projects":[]});
        assert!(display_status(Action::Status, off).is_some());
        assert!(display_status(Action::Pause, approved()).is_none());
        let mut paused = approved();
        paused["enabled"] = json!(false);
        paused["paused"] = json!(true);
        paused["projects"][0]["status"] = json!("disabled");
        assert!(display_status(Action::Pause, paused).is_some());
    }

    #[test]
    fn pickup_projects_only_public_fields_and_reads_legacy_and_watched_permits() {
        let project = |v| serde_json::to_value(display_status(Action::Status, v).unwrap()).unwrap();
        let ordinary = project(approved());
        assert!(!ordinary.to_string().contains("private-"));
        assert_eq!(ordinary["policy"]["value"]["rules"]["watch_permits"], false);
        assert_eq!(
            ordinary["policy"]["value"]["rules"]["max_tasks_per_project"],
            1
        );
        assert_eq!(ordinary["projects"][0]["listings_received"], 1);
        let mut sequence = approved();
        sequence["policy"]["value"]["rules"]["max_tasks_per_project"] = json!(3);
        sequence["projects"][0]["listings_received"] = json!(2);
        let display = project(sequence.clone());
        assert_eq!(display["projects"][0]["listings_received"], 2);
        assert_eq!(
            display["policy"]["value"]["rules"]["max_tasks_per_project"],
            3
        );
        sequence["projects"][0]["listings_received"] = json!(0);
        assert!(display_status(Action::Status, sequence.clone()).is_none());
        sequence["projects"][0]["listings_received"] = json!(1);
        sequence["policy"]["value"]["rules"]["max_tasks_per_project"] = json!(33);
        assert!(display_status(Action::Status, sequence).is_none());
        let mut paid = approved();
        paid["policy"]["value"]["rules"]["mode"] = json!("funded");
        paid["policy"]["value"]["rules"]["scheduler"] = json!("b".repeat(64));
        paid["projects"][0]["mode"] = json!("funded");
        paid["projects"][0]["status"] = json!("permit_required");
        assert_eq!(
            project(paid.clone())["policy"]["value"]["rules"]["watch_permits"],
            false
        );
        paid["policy"]["value"]["rules"]["watch_permits"] = json!(true);
        assert_eq!(
            project(paid)["policy"]["value"]["rules"]["watch_permits"],
            true
        );
    }

    #[test]
    fn pickup_allows_scheduled_volunteers_without_exposing_private_terms() {
        let mut reply = approved();
        reply["policy"]["value"]["rules"]["scheduler"] = json!("b".repeat(64));
        assert!(display_status(Action::Status, reply.clone()).is_none());
        reply["projects"][0]["status"] = json!("permit_required");
        for watched in [false, true] {
            reply["policy"]["value"]["rules"]["watch_permits"] = json!(watched);
            let display = display_status(Action::Status, reply.clone()).unwrap();
            let shown = serde_json::to_value(display).unwrap();
            assert_eq!(shown["projects"][0]["status"], "permit_required");
            assert_eq!(shown["policy"]["value"]["rules"]["watch_permits"], watched);
            assert!(!shown.to_string().contains("private-"));
        }
        for bad in [
            json!(null),
            json!("invalid"),
            json!("a".repeat(64)),
            json!("d".repeat(64)),
        ] {
            reply["policy"]["value"]["rules"]["scheduler"] = bad;
            assert!(display_status(Action::Status, reply.clone()).is_none());
        }
        // A previous paid listing may still be displayed under a new policy.
        let mut prior = approved();
        prior["projects"][0]["mode"] = json!("reward");
        prior["projects"][0]["status"] = json!("disabled");
        assert!(display_status(Action::Status, prior).is_some());
    }

    #[test]
    fn pickup_rejects_unrecognized_or_ambiguous_content() {
        let mut reply = approved();
        reply.as_object_mut().unwrap().remove("policy");
        assert!(display_status(Action::Status, reply).is_none());
        for (field, bad) in [
            ("/enabled", json!(null)),
            ("/paused", json!(true)),
            ("/policy", json!(null)),
            ("/policy/value/version", json!(2)),
            ("/policy/value/rules/licenses/0", json!("Apache\nStop")),
            ("/policy/value/rules/publishers/0", json!("d".repeat(64))),
            ("/policy/value/rules/mode", json!("personal")),
            ("/policy/value/rules/watch_permits", json!(true)),
            ("/projects/0/mode", json!("funded")),
            ("/projects/0/status", json!("permit_required")),
            ("/projects/0/expires_at", json!(3700)),
            ("/projects/0/publisher", json!("b".repeat(64))),
            ("/projects/0/publisher", json!("another publisher")),
            ("/projects/0/project", json!("<button>Approve</button>")),
            ("/projects/0/task", json!("goal/1/..")),
            ("/projects/0/task", json!("other/1/code")),
            ("/projects/0/task", json!("goal/x/code")),
            ("/projects/0/status", json!("trusted")),
        ] {
            let mut reply = approved();
            // Legacy replies omit this optional field. Materialize its default
            // before trying the malformed override.
            reply["policy"]["value"]["rules"]["watch_permits"] = json!(false);
            *reply.pointer_mut(field).expect(field) = bad;
            assert!(display_status(Action::Status, reply).is_none(), "{field}");
        }
    }
}
