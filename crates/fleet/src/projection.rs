//! Allowlist projection of authenticated local Core v1 status responses.
//! A dashboard contains private text, paths, account details and other nodes'
//! profiles. Never serialize a dashboard fragment or copy a job label here.

use crate::{Agent, PER_NODE, Phase, display_name};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const FRESH_SECONDS: u64 = 15;

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}

fn includes(v: &Value, id: &str) -> bool {
    rows(v).any(|s| s == id)
}

fn identifier(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| crate::bytes::<32>(s).is_ok())
}

fn name(profile: &Value, alias: &str) -> String {
    let value = profile["name"].as_str().unwrap_or_default();
    // Core also accepts typographic apostrophes. Only the narrower portable
    // alphabet crosses the wire. Never fall back to a model or account name.
    if display_name(value)
        && value.contains(' ')
        && value.split(' ').all(|part| {
            part.chars().any(char::is_alphabetic)
                && part
                    .chars()
                    .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’'))
        })
    {
        value.replace('’', "'")
    } else {
        format!("Agent {}", &alias[..8])
    }
}

// Keep evidence of an unconfirmed start local to the merge. An Unknown
// report must never carry a project, timestamp or progress to another device.
struct Observation {
    agent: Agent,
    current_start: bool,
}

fn rank(observation: &Observation) -> (u8, Option<u64>, bool) {
    let a = &observation.agent;
    let priority = match a.state {
        Phase::Working | Phase::Validating | Phase::Reviewing => 8,
        Phase::Claimed => 7,
        // An unexpired Start with no matching worker takes precedence over
        // unrelated inactivity, but never over a confirmed job or reservation.
        Phase::Unknown if observation.current_start => 6,
        Phase::Blocked => 5,
        Phase::Waiting => 4,
        // An old acceptance cannot hide a more recent attempt elsewhere.
        Phase::Completed | Phase::Idle => 2,
        Phase::Paused => 1,
        Phase::Unknown => 0,
    };
    (priority, a.updated_at, a.state == Phase::Completed)
}

/// Supply one snapshot per authorized project on a single computer. The
/// unscoped dashboard with no projects has no registered profiles. Times are
/// Unix seconds. A missing report is not evidence that a worker is running.
pub fn project(snapshots: &[Value], now: u64) -> Result<Vec<Agent>, String> {
    let Some(first) = snapshots.first() else {
        return Ok(Vec::new());
    };
    let node = identifier(&first["device"]["id"]).ok_or("invalid Core device")?;
    let mut views = BTreeMap::new();
    let mut retired = BTreeSet::new();
    let mut latest = first;
    let order = |s: &Value| (s["time"].as_u64(), s["revision"].as_u64());
    for s in snapshots {
        if s["device"]["id"] != node {
            return Err("Core status responses belong to different devices".into());
        }
        if s["version"] != 1 || s["time"].as_u64().unwrap_or_default() == 0 {
            return Err("unsupported Core status response".into());
        }
        if order(s) >= order(latest) {
            latest = s;
        }
        if let Some(project) = s["view"]["project"].as_str().filter(|p| !p.is_empty()) {
            let selected = views.entry(project).or_insert(s);
            if order(s) >= order(selected) {
                *selected = s;
            }
            retired.extend(entries(&s["view"]["retired_agents"]).map(|(id, _)| id.as_str()));
            retired.extend(
                entries(&s["lifecycle"])
                    .filter_map(|(id, life)| (life["state"] == "retired").then_some(id.as_str())),
            );
        }
    }

    // Each response has the node-wide binding list and local jobs, but the
    // registration flag is scoped to the selected view. Intersect the two
    // reports so a disconnected account cannot reappear via an older view.
    let bindings: BTreeMap<_, _> = rows(&latest["bindings"])
        .filter_map(|b| Some((identifier(&b["agent"])?, b)))
        .collect();
    let mut roster = BTreeMap::<String, Observation>::new();
    for (project, s) in views {
        let Some(summary) = rows(&latest["projects"]).find(|p| p["id"] == project) else {
            continue;
        };
        let grant = &s["policy"]["grants"][node];
        if s["policy"]["project"] != project
            || grant["device"]["id"] != node
            || !rows(&s["projects"]).any(|p| p["id"] == project)
            || !grant["expires"]
                .as_u64()
                .is_some_and(|until| until == 0 || until > now)
        {
            continue;
        }
        let p = Project::new(s, latest, summary, node, now);
        for b in rows(&s["bindings"]).filter(|b| b["registered"] == true) {
            let Some(id) = identifier(&b["agent"]) else {
                continue;
            };
            let Some(&current) = bindings.get(id) else {
                continue;
            };
            let profile = &s["view"]["agents"][id];
            let life = &s["lifecycle"][id];
            if retired.contains(id)
                || profile["node"] != node
                || !matches!(life["state"].as_str(), Some("connected" | "paused"))
                || life["id"] != id
                || !includes(&b["projects"], project)
                || !includes(&current["projects"], project)
                || !["id", "account", "model", "provider"]
                    .iter()
                    .all(|&k| current[k] == b[k])
                || !["model", "provider"]
                    .iter()
                    .all(|&k| profile[k].is_string() && profile[k] == b[k])
            {
                continue;
            }
            let observed = p.agent(id, b, current);
            if roster
                .get(&observed.agent.id)
                .is_none_or(|old| rank(&observed) > rank(old))
            {
                roster.insert(observed.agent.id.clone(), observed);
            }
            if roster.len() > PER_NODE {
                return Err("Core roster exceeds 128 local agents".into());
            }
        }
    }
    Ok(roster.into_values().map(|o| o.agent).collect())
}

struct Project<'a> {
    status: &'a Value,
    view: &'a Value,
    latest: &'a Value,
    summary: &'a Value,
    node: &'a str,
    now: u64,
    alias: String,
    claims: BTreeMap<&'a str, &'a Value>,
    history: BTreeMap<&'a str, (u64, &'a Value)>,
    counts: BTreeMap<&'a str, (u32, u32)>,
}

impl<'a> Project<'a> {
    fn new(
        status: &'a Value,
        latest: &'a Value,
        summary: &'a Value,
        node: &'a str,
        now: u64,
    ) -> Self {
        let view = &status["view"];
        let hash = blake3::hash(view["project"].as_str().unwrap_or_default().as_bytes()).to_hex();
        let mut p = Self {
            status,
            view,
            latest,
            summary,
            node,
            now,
            alias: format!("Project {}", &hash[..8]),
            claims: BTreeMap::new(),
            history: BTreeMap::new(),
            counts: BTreeMap::new(),
        };
        // Match Core's goal counts. Superseded revisions never contribute,
        // and cancelled tasks are not counted as successful completions.
        for (_, t) in entries(&view["tasks"]) {
            if let Some(o) = p.objective(t) {
                let (done, total) = p.counts.entry(o).or_default();
                *total += 1;
                *done += u32::from(t["accepted"].is_string());
            }
        }
        for (key, a) in entries(&view["attempts"]) {
            let Some(id) = a["agent"].as_str() else {
                continue;
            };
            if a["id"] != key.as_str() || view["agents"][id]["node"] != node {
                continue;
            }
            if p.active(a) {
                p.claims.insert(id, a);
            }
            // Start and Renew do not carry a new attempt timestamp. A
            // submitted result has its own recorded creation time.
            let at = p
                .submission(a)
                .and_then(|c| p.recorded(&c["created"]))
                .or_else(|| p.recorded(&a["updated"]));
            if let Some(at) = at
                && p.history.get(id).is_none_or(|(old, _)| *old < at)
            {
                p.history.insert(id, (at, a));
            }
        }
        p
    }

    fn recorded(&self, value: &Value) -> Option<u64> {
        value
            .as_u64()
            .filter(|&at| at > 0 && at <= self.now && Some(at) <= self.status["time"].as_u64())
    }

    fn objective(&self, t: &'a Value) -> Option<&'a str> {
        let id = t["objective"].as_str()?;
        let o = &self.view["objectives"][id];
        (o["id"] == id
            && o["revision"].is_u64()
            && o["revision"] == t["revision"]
            && !includes(&self.view["dismissed"], id))
        .then_some(id)
    }

    fn current_task(&self, task: &str) -> bool {
        let t = &self.view["tasks"][task];
        t["id"] == task
            && t["cancelled"] == false
            && t["accepted"].is_null()
            && self.objective(t).is_some()
            && matches!(
                self.status["states"][task].as_str(),
                Some(
                    "ready"
                        | "claimed"
                        | "running"
                        | "validation"
                        | "review"
                        | "integration"
                        | "rejected"
                        | "reopened"
                        | "suspended"
                )
            )
    }

    fn active(&self, a: &Value) -> bool {
        let Some(task) = a["task"].as_str() else {
            return false;
        };
        let state = &self.status["states"][task];
        self.current_task(task)
            && self.status["active_attempts"][task] == a["id"]
            && ((a["started"] == true && state == "running")
                || (a["started"] == false && state == "claimed"))
            && a["epoch"] == self.view["epoch"]
            && a["round"] == self.view["tasks"][task]["round"]
            && a["until"].as_u64().is_some_and(|until| until > self.now)
            && (a["basis"] == "" || a["basis"] == self.status["spec_hash"])
            && a["suspended"] == false
            && a["failure"].is_null()
            && a["result"].is_null()
    }

    fn submission(&self, a: &Value) -> Option<&'a Value> {
        let id = a["result"].as_str()?;
        let c = &self.view["candidates"][id];
        (c["id"] == id && c["attempt"] == a["id"] && c["task"] == a["task"]).then_some(c)
    }

    fn current_candidate(&self, c: &Value, task: &str) -> bool {
        c["task"] == task
            && c["round"] == self.view["tasks"][task]["round"]
            && c["epoch"] == self.view["epoch"]
            && c["spec"] == self.status["spec_hash"]
            && c["reopened"] == false
            && c["invalidated_by"].is_null()
    }

    fn independent(&self, id: &str, c: &Value) -> bool {
        let policy = &self.status["policy"];
        let agent = &self.view["agents"][id];
        if policy["grants"][self.node]["trusted"] != true
            || !includes(&agent["capabilities"], "review")
            || includes(&c["authors"], id)
            || c["reviews"].get(id).is_some()
            || (c["risk"] != "routine"
                && entries(&c["reviews"]).count() >= 2
                && entries(&c["reviews"]).all(|(_, v)| v["family"] == agent["family"]))
        {
            return false;
        }
        let roster = &policy["public_reviews"];
        if roster.is_null() {
            return true;
        }
        let operators = &roster["operators"];
        let Some(group) = operators[self.node].as_str() else {
            return false;
        };
        let separate = |node: &str| operators[node].as_str().is_some_and(|other| other != group);
        !includes(&roster["excluded"], group)
            && c["validator"].as_str().is_none_or(separate)
            && rows(&c["authors"])
                .filter_map(Value::as_str)
                .chain(entries(&c["reviews"]).map(|(id, _)| id.as_str()))
                .all(|other| {
                    self.view["agents"][other]["node"]
                        .as_str()
                        .is_some_and(separate)
                })
    }

    fn job(&self, job: &Value, id: &str) -> Option<(Phase, u64)> {
        let op = &job["operation"];
        let started = self.recorded(&job["started"])?;
        if job["provider"] != self.view["agents"][id]["provider"] {
            return None;
        }
        let task = job["task"].as_str();
        if task.is_some_and(|t| !self.current_task(t)) {
            return None;
        }
        let phase = match op["kind"].as_str()? {
            "implement" => {
                let a = &self.view["attempts"][op["attempt"].as_str()?];
                if a["id"] != op["attempt"]
                    || a["agent"] != id
                    || a["task"] != job["task"]
                    || a["started"] != true
                    || !self.active(a)
                {
                    return None;
                }
                let progress = &job["progress"];
                let testing = progress["phase"].is_null()
                    && progress["step"].as_str().is_some_and(|step| {
                        matches!(
                            step,
                            "Testing private draft"
                                | "Checking proposed edits"
                                | "Processing check results"
                        ) || step.starts_with("Running check ")
                    });
                if testing {
                    Phase::Validating
                } else {
                    Phase::Working
                }
            }
            "review" => {
                let key = op["candidate"].as_str()?;
                let c = &self.view["candidates"][key];
                if c["id"] != key
                    || self.status["gates"][key] != "review"
                    || !self.current_candidate(c, task?)
                    || !self.independent(id, c)
                {
                    return None;
                }
                Phase::Reviewing
            }
            "plan" => {
                let key = op["objective"].as_str()?;
                let o = &self.view["objectives"][key];
                if o["id"] != key
                    || o["planned"] != false
                    || o["revision"] != op["revision"]
                    || includes(&self.view["dismissed"], key)
                {
                    return None;
                }
                Phase::Working
            }
            "assist" if task.is_some() => Phase::Working,
            "discover" | "benchmark" | "benchmark_edits" if task.is_none() => Phase::Working,
            // Validation, reproduction and publication belong to the machine.
            // They must never turn the candidate's author into a live worker.
            _ => return None,
        };
        Some((phase, started))
    }

    fn agent(&self, id: &str, b: &Value, current: &Value) -> Observation {
        let agent = &self.view["agents"][id];
        let opaque = blake3::hash(id.as_bytes()).to_hex().to_string();
        let mut observed = Observation {
            current_start: false,
            agent: Agent {
                name: name(&agent["profile"], &opaque),
                id: opaque,
                state: Phase::Unknown,
                project: None,
                updated_at: None,
                done: None,
                total: None,
            },
        };
        let row = &mut observed.agent;
        let fresh = |s: &Value| {
            s["time"]
                .as_u64()
                .and_then(|at| self.now.checked_sub(at))
                .is_some_and(|age| age < FRESH_SECONDS)
        };
        if !fresh(self.status) || !fresh(self.latest) {
            return observed;
        }
        let contribution = &self.latest["contribution"];
        if self.view["paused"] == true
            || self.summary["paused"] == true
            || current["disabled"] == true
            || self.status["lifecycle"][id]["state"] == "paused"
            || contribution["enabled"] == false
        {
            row.state = Phase::Paused;
            return observed;
        }
        if self.summary["pending"] != 0
            || self.summary["spec_ready"] != true
            || !rows(&self.status["projects"]).any(|p| {
                p["id"] == self.view["project"] && p["pending"] == 0 && p["spec_ready"] == true
            })
            || !self.view["epoch"].is_u64()
            || self.status["policy"]["epoch"] != self.view["epoch"]
        {
            return observed;
        }
        if self.status["enrolled"] != true
            || b["personal_blocked"] == true
            || !matches!(
                self.summary["role"].as_str(),
                Some("owner" | "maintainer" | "executor")
            )
        {
            row.state = Phase::Blocked;
            return observed;
        }
        let job = rows(&self.latest["jobs"])
            .find(|job| job["project"] == self.view["project"] && job["agent"] == id);
        let claim = self.claims.get(id).copied();
        observed.current_start = claim.is_some_and(|a| a["started"] == true);
        let task = if let Some(job) = job {
            let Some((state, started)) = self.job(job, id) else {
                return observed;
            };
            row.state = state;
            row.updated_at = Some(started).max(
                claim
                    .filter(|a| a["id"] == job["operation"]["attempt"])
                    .and_then(|a| self.recorded(&a["updated"])),
            );
            job["task"].as_str()
        } else if contribution["provider_slots"][b["provider"].as_str().unwrap_or_default()] == 0 {
            // A zero slot limit stops new dispatch, not a job already running.
            row.state = Phase::Paused;
            return observed;
        } else if let Some(a) = claim {
            // A signed Start without a matching process can survive a crash.
            if a["started"] != false {
                return observed;
            }
            row.state = Phase::Claimed;
            row.updated_at = self.recorded(&a["updated"]);
            a["task"].as_str()
        } else {
            // "available" records the outcome of the last provider request.
            // An old failure can outlive both the retry and a budget reset.
            // Only current restrictions may mask a later accepted result.
            row.state = if !current["funding_hold"].is_null()
                || !current["accelerator_hold"].is_null()
                || current["directed_budget"]
                    .as_bool()
                    .or_else(|| current["budget"].as_bool())
                    == Some(false)
            {
                Phase::Blocked
            } else if current["retry_at"].as_u64().is_some_and(|at| at > self.now) {
                Phase::Waiting
            } else {
                Phase::Idle
            };
            // A short review may have finished between reports. The runtime
            // supplies only the local reviewer's authenticated event time.
            // Do not reuse a previous author's task, count a vote as a task
            // completion, or report a live reviewer without a current job.
            let authored = self.history.get(id).copied();
            if let Some(reviewed) = self.recorded(&self.status["fleet_review_times"][id])
                && authored.is_none_or(|(at, _)| reviewed > at)
            {
                row.updated_at = Some(reviewed);
                return observed;
            }
            let Some((at, a)) = authored else {
                return observed;
            };
            row.updated_at = Some(at);
            let Some(task) = a["task"].as_str() else {
                return observed;
            };
            let t = &self.view["tasks"][task];
            if self.objective(t).is_none() || a["round"] != t["round"] || t["cancelled"] != false {
                return observed;
            }
            if let Some(c) = self.submission(a)
                && self.current_candidate(c, task)
            {
                if t["accepted"] == c["id"] && self.status["states"][task] == "completed" {
                    if row.state == Phase::Idle {
                        row.state = Phase::Completed;
                    }
                } else if self.current_task(task)
                    && matches!(
                        self.status["gates"][a["result"].as_str().unwrap_or_default()].as_str(),
                        Some("tests" | "review" | "visual" | "permission" | "approved")
                    )
                {
                    if row.state == Phase::Idle {
                        row.state = Phase::Waiting;
                    }
                } else {
                    return observed;
                }
            } else if self.status["states"][task] == "blocked" && a["epoch"] == self.view["epoch"] {
                row.state = Phase::Blocked;
            } else {
                return observed;
            }
            Some(task)
        };
        row.project = Some(self.alias.clone());
        if let Some((done, total)) = task
            .and_then(|id| self.objective(&self.view["tasks"][id]))
            .and_then(|id| self.counts.get(id))
        {
            row.done = Some(*done);
            row.total = Some(*total);
        }
        observed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NODE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const AGENT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const OTHER: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    const PROJECT: &str = "private-customer";

    fn snapshot(project: &str) -> Value {
        let projects = [PROJECT, "other-project"].map(|id| {
            json!({
                "id":id,"name":"Customer's checkout","spec_ready":true,"pending":0,
                "paused":false,"role":"owner"
            })
        });
        let mut status = json!({
            "version":1, "device":{"id":NODE}, "time":1000, "revision":1, "projects":projects,
            "assigned":true,"enrolled":true, "spec_hash":"private-spec",
            "policy":{"project":project,"epoch":3,"grants":{(NODE):{
                "device":{"id":NODE},"trusted":true,"role":"owner","expires":0
            }}},
            "bindings":[{"id":"adapter","agent":AGENT,"registered":true,"provider":"local",
                "model":"licensed-model","account":"private-allowance","available":true,
                "projects":[PROJECT,"other-project"],"disabled":false}],
            "lifecycle":{(AGENT):{"id":AGENT,"state":"connected"}},
            "contribution":{"enabled":true,"provider_slots":{"local":1}},
            "view":{"project":project,"epoch":3,"paused":false,"agents":{}},
            "jobs":[],"states":{"task":"ready","done":"completed","old":"superseded"},
            "active_attempts":{},"gates":{},"rewards":{"wallet":"private-wallet"}
        });
        status["view"]["agents"][AGENT] = json!({
            "node":NODE,"provider":"local","model":"licensed-model","family":"model-family",
            "profile":{"name":"Fixture O’Test","presentation":"private biography"},
            "capabilities":["implement","review","plan"]
        });
        status["view"]["objectives"] = json!({
            "goal":{"id":"goal","revision":2,"planned":true,"title":"Customer request"}
        });
        status["view"]["tasks"] = json!({
            "task":{"id":"task","objective":"goal","revision":2,"round":1,"cancelled":false},
            "done":{"id":"done","objective":"goal","revision":2,"round":1,"cancelled":false,"accepted":"ok"},
            "old":{"id":"old","objective":"goal","revision":1,"accepted":"old-ok"}
        });
        status
    }

    fn claim(s: &mut Value, started: bool) {
        s["view"]["attempts"] = json!({"attempt":{
            "id":"attempt","task":"task","agent":AGENT,"started":started,"suspended":false,
            "round":1,"epoch":3,"basis":"private-spec","until":1010,"updated":971,
            "checkpoint":"private source","result":null,"failure":null
        }});
        s["active_attempts"]["task"] = json!("attempt");
        s["states"]["task"] = if started {
            json!("running")
        } else {
            json!("claimed")
        };
    }

    fn live() -> Value {
        let mut s = snapshot(PROJECT);
        claim(&mut s, true);
        s["jobs"] = json!([{"project":PROJECT,"agent":AGENT,"provider":"local","task":"task",
            "operation":{"kind":"implement","attempt":"attempt"},"started":972,
            "label":"private job", "progress":{"step":"Read source","phase":"private prompt"}}]);
        s
    }

    fn candidate() -> Value {
        json!({"id":"result","task":"task","attempt":"attempt","authors":[AGENT],
            "round":1,"spec":"private-spec","epoch":3,"created":981,"risk":"routine",
            "reviews":{},"reopened":false,"validator":null})
    }

    fn one(s: &Value, now: u64) -> Agent {
        let mut agents = project(std::slice::from_ref(s), now).unwrap();
        assert_eq!(agents.len(), 1);
        agents.remove(0)
    }

    #[test]
    fn roster_is_local_registered_scoped_and_sanitized() {
        let mut s = live();
        s["view"]["agents"][OTHER] = json!({"node":OTHER,"profile":{"name":"Other Person"}});
        s["peer_work"] = json!([{"agent":OTHER,"task":"task","label":"peer label"}]);
        let row = one(&s, 1001);
        assert_eq!(row.name, "Fixture O'Test");
        assert_eq!(row.state, Phase::Working);
        assert_eq!(row.updated_at, Some(972));
        assert_eq!((row.done, row.total), (Some(1), Some(2)));
        let hash = blake3::hash(PROJECT.as_bytes()).to_hex();
        assert_eq!(row.project, Some(format!("Project {}", &hash[..8])));
        assert!(identifier(&json!(row.id)).is_some());
        let wire = serde_json::to_string(&row).unwrap();
        for private in [
            NODE,
            AGENT,
            OTHER,
            PROJECT,
            "private",
            "local",
            "licensed-model",
            "adapter",
            "Customer",
            "Other Person",
            "peer label",
        ] {
            assert!(!wire.contains(private));
        }
        for name in [
            "Unpaired",
            "Fake <b>Agent</b>",
            "First\nLast",
            "/private/checkout",
            "name@example.org Account",
            "First\u{202e} Last",
            &"長 ".repeat(49),
        ] {
            s["view"]["agents"][AGENT]["profile"]["name"] = json!(name);
            assert_eq!(one(&s, 1000).name, format!("Agent {}", &row.id[..8]));
        }
    }

    #[test]
    fn local_access_changes_and_mixed_devices_fail_closed() {
        let s = snapshot(PROJECT);
        let mut empty = s.clone();
        empty["projects"] = json!([]);
        empty["view"] = Value::Null;
        assert!(project(&[empty], 1000).unwrap().is_empty());
        let mut mixed = s.clone();
        mixed["device"]["id"] = json!(OTHER);
        assert!(project(&[s.clone(), mixed], 1000).is_err());
        for (path, replacement) in [
            ("/bindings/0/registered".to_owned(), json!(false)),
            ("/bindings/0/projects".to_owned(), json!(["other-project"])),
            ("/bindings/0/model".to_owned(), json!("other-model")),
            (format!("/view/agents/{AGENT}/node"), json!(OTHER)),
            (format!("/lifecycle/{AGENT}/state"), json!("detached")),
            (format!("/lifecycle/{AGENT}/state"), json!("retired")),
            (format!("/policy/grants/{NODE}/expires"), json!(1000)),
        ] {
            let mut changed = s.clone();
            *changed.pointer_mut(&path).unwrap() = replacement;
            assert!(project(&[changed], 1000).unwrap().is_empty(), "{path}");
        }
        let mut changed = snapshot("other-project");
        changed["time"] = json!(1001);
        changed["bindings"][0]["registered"] = json!(false);
        changed["bindings"][0]["account"] = json!("different-account");
        assert!(project(&[changed, s.clone()], 1001).unwrap().is_empty());
        let mut retired = snapshot("other-project");
        retired["view"]["retired_agents"] = json!({(AGENT):"retired"});
        assert!(project(&[s, retired], 1000).unwrap().is_empty());
    }

    #[test]
    fn deduplicates_across_projects_using_only_current_processes() {
        let s = live();
        let mut second = snapshot("other-project");
        second["jobs"] = s["jobs"].clone();
        let live_row = one(&s, 1000);
        assert_eq!(one(&second, 1000).state, Phase::Idle);
        assert_eq!(
            project(&[s.clone(), second.clone()], 1000).unwrap(),
            std::slice::from_ref(&live_row)
        );
        assert_eq!(
            project(&[second.clone(), s.clone()], 1000).unwrap(),
            [live_row]
        );
        second["jobs"] = json!([]);
        second["time"] = json!(1001);
        let result = project(&[second, s], 1001).unwrap();
        assert_eq!(result.len(), 1);
        assert_ne!(result[0].state, Phase::Working);
        let mut paused = live();
        paused["revision"] = json!(2);
        paused["view"]["paused"] = json!(true);
        assert_eq!(
            project(&[paused, live()], 1000).unwrap()[0].state,
            Phase::Paused
        );
    }

    fn both_orders(a: &Value, b: &Value, now: u64, expected: &Agent) {
        for pair in [[a.clone(), b.clone()], [b.clone(), a.clone()]] {
            assert_eq!(project(&pair, now).unwrap(), std::slice::from_ref(expected));
        }
    }

    #[test]
    fn unconfirmed_start_outweighs_inactive_projects_only_while_current() {
        let mut orphan = snapshot(PROJECT);
        claim(&mut orphan, true);
        let unknown = one(&orphan, 1001);
        assert_eq!(unknown.state, Phase::Unknown);
        let mut other = snapshot("other-project");
        both_orders(&orphan, &other, 1001, &unknown);
        for (field, value, phase) in [
            ("available", json!(false), Phase::Idle),
            ("funding_hold", json!("pending usage"), Phase::Blocked),
            ("retry_at", json!(1020), Phase::Waiting),
        ] {
            let mut inactive = other.clone();
            inactive["bindings"][0][field] = value;
            assert_eq!(one(&inactive, 1001).state, phase);
            both_orders(&orphan, &inactive, 1001, &unknown);
        }
        let expired = one(&orphan, 1010);
        assert_eq!(expired.state, Phase::Idle);
        assert!(expired.project.is_none() && expired.done.is_none() && expired.total.is_none());
        both_orders(&orphan, &other, 1010, &expired);
        let mut ended = live();
        ended["jobs"] = json!([]);
        ended["view"]["attempts"]["attempt"]["result"] = json!("result");
        ended["view"]["candidates"] = json!({"result":candidate()});
        ended["states"]["task"] = json!("completed");
        ended["view"]["tasks"]["task"]["accepted"] = json!("result");
        let completed = one(&ended, 1001);
        assert_eq!(completed.state, Phase::Completed);
        claim(&mut other, true);
        both_orders(&ended, &other, 1001, &unknown);
        both_orders(&ended, &other, 1010, &completed);

        // Even an extended lease cannot keep an old dashboard current.
        other["view"]["attempts"]["attempt"]["until"] = json!(1200);
        ended["time"] = json!(1015);
        both_orders(&ended, &other, 1015, &completed);
    }

    #[test]
    fn confirmed_jobs_and_reservations_win_over_an_unconfirmed_start() {
        let mut orphan = snapshot("other-project");
        claim(&mut orphan, true);
        let mut current = snapshot(PROJECT);
        claim(&mut current, false);
        let reserved = one(&current, 1001);
        assert_eq!(reserved.state, Phase::Claimed);
        both_orders(&orphan, &current, 1001, &reserved);
        let running = live();
        orphan["jobs"] = running["jobs"].clone();
        both_orders(&orphan, &running, 1001, &one(&running, 1001));
        let mut validating = running;
        validating["jobs"][0]["progress"] = json!({"step":"Testing private draft"});
        orphan["jobs"] = validating["jobs"].clone();
        both_orders(&orphan, &validating, 1001, &one(&validating, 1001));
    }

    #[test]
    fn renewals_never_create_progress_or_a_running_job() {
        let mut s = snapshot(PROJECT);
        let idle = one(&s, 1000);
        assert_eq!(
            (idle.state, idle.updated_at, idle.project),
            (Phase::Idle, None, None)
        );
        claim(&mut s, false);
        assert_eq!(one(&s, 1001).state, Phase::Claimed);
        s["view"]["attempts"]["attempt"]["until"] = json!(1180);
        assert_eq!(one(&s, 1009).updated_at, Some(971));
        claim(&mut s, true);
        let orphan = one(&s, 1001);
        assert_eq!(orphan.state, Phase::Unknown);
        assert_eq!(
            (orphan.project, orphan.done, orphan.total, orphan.updated_at),
            (None, None, None, None)
        );
        assert_eq!(one(&s, 1010).state, Phase::Idle);
        for (path, replacement) in [
            ("/view/attempts/attempt/epoch", json!(1)),
            ("/view/attempts/attempt/round", json!(2)),
            ("/view/attempts/attempt/basis", json!("previous")),
            ("/view/attempts/attempt/failure", json!("failed")),
            ("/view/attempts/attempt/suspended", json!(true)),
            ("/view/attempts/attempt/result", json!("submitted")),
            ("/active_attempts/task", json!("different")),
            ("/view/objectives/goal/revision", json!(3)),
            ("/view/tasks/task/cancelled", json!(true)),
            ("/projects/0/pending", json!(3)),
            ("/jobs/0/started", json!(1001)),
            ("/jobs/0/provider", json!("other")),
        ] {
            let mut changed = live();
            *changed.pointer_mut(path).unwrap() = replacement;
            assert_eq!(one(&changed, 1000).state, Phase::Unknown, "{path}");
        }
        assert_eq!(one(&live(), 1010).state, Phase::Unknown);
        for now in [999, 1015] {
            let stale = one(&live(), now);
            assert_eq!(
                (stale.state, stale.updated_at, stale.total),
                (Phase::Unknown, None, None)
            );
        }
    }

    #[test]
    fn pauses_and_validation_are_scoped_to_real_jobs() {
        let mut s = live();
        s["bindings"][0]["available"] = json!(false);
        s["contribution"]["provider_slots"]["local"] = json!(0);
        assert_eq!(one(&s, 1000).state, Phase::Working);
        s["jobs"][0]["progress"] = json!({"step":"Testing private draft"});
        assert_eq!(one(&s, 1000).state, Phase::Validating);
        s["jobs"][0]["progress"]["phase"] = json!("Generating");
        assert_eq!(one(&s, 1000).state, Phase::Working);
        s["jobs"] = json!([]);
        assert_eq!(one(&s, 1000).state, Phase::Paused);
        for path in [
            "/view/paused".to_owned(),
            "/bindings/0/disabled".to_owned(),
            format!("/lifecycle/{AGENT}/state"),
            "/contribution/enabled".to_owned(),
        ] {
            let mut changed = live();
            *changed.pointer_mut(&path).unwrap() = if path.ends_with("state") {
                json!("paused")
            } else {
                json!(!path.ends_with("enabled"))
            };
            assert_eq!(one(&changed, 1000).state, Phase::Paused);
        }
    }

    #[test]
    fn submission_does_not_credit_an_author_for_independent_work() {
        let mut s = live();
        s["view"]["attempts"]["attempt"]["result"] = json!("result");
        s["view"]["candidates"] = json!({"result":candidate()});
        s["states"]["task"] = json!("validation");
        s["gates"]["result"] = json!("tests");
        s["jobs"][0]["agent"] = Value::Null;
        s["jobs"][0]["operation"] = json!({"kind":"validate","candidate":"result"});
        let waiting = one(&s, 1000);
        assert_eq!(
            (waiting.state, waiting.updated_at),
            (Phase::Waiting, Some(981))
        );
        s["states"]["task"] = json!("completed");
        s["view"]["tasks"]["task"]["accepted"] = json!("result");
        let done = one(&s, 1000);
        assert_eq!(
            (done.state, done.done, done.total),
            (Phase::Completed, Some(2), Some(2))
        );
        for (field, reason, state) in [
            ("available", json!(false), Phase::Completed),
            ("funding_hold", json!("unresolved charge"), Phase::Blocked),
            ("accelerator_hold", json!("heat"), Phase::Blocked),
            ("directed_budget", json!(false), Phase::Blocked),
            ("retry_at", json!(1020), Phase::Waiting),
        ] {
            let mut limited = s.clone();
            limited["bindings"][0][field] = reason;
            let row = one(&limited, 1000);
            assert_eq!(
                (row.state, row.done, row.total),
                (state, Some(2), Some(2)),
                "{field}"
            );
        }
        let mut directed = s.clone();
        directed["bindings"][0]["budget"] = json!(false);
        directed["bindings"][0]["directed_budget"] = json!(true);
        assert_eq!(one(&directed, 1000).state, Phase::Completed);
        // A retry that starts after acceptance may delay the next assignment.
        // The same signed snapshot should recover at the deadline without
        // requiring a successful model call to overwrite the earlier error.
        directed["bindings"][0]["available"] = json!(false);
        directed["bindings"][0]["retry_at"] = json!(1003);
        assert_eq!(one(&directed, 1002).state, Phase::Waiting);
        let recovered = one(&directed, 1003);
        assert_eq!(recovered, done);
        directed["bindings"][0]["funding_hold"] = json!("pending usage");
        assert_eq!(one(&directed, 1003).state, Phase::Blocked);
        let mut newer = snapshot("other-project");
        claim(&mut newer, false);
        newer["view"]["attempts"]["attempt"]["failure"] = json!("stopped");
        newer["view"]["attempts"]["attempt"]["updated"] = json!(993);
        newer["states"]["task"] = json!("ready");
        newer["active_attempts"] = json!({});
        let rows = project(&[s.clone(), newer], 1000).unwrap();
        assert_eq!(
            (rows[0].state, rows[0].updated_at),
            (Phase::Idle, Some(993))
        );
        s["view"]["tasks"]["task"]["accepted"] = json!("alternative");
        assert_eq!(one(&s, 1000).state, Phase::Idle);
    }

    #[test]
    fn fleet_review_time_survives_between_polls_without_attributing_work() {
        let mut s = snapshot(PROJECT);
        // Neither a summary nor another reviewer's timestamp names this
        // worker. Future and malformed times do not count either.
        s["history"] = json!([{"summary":"Review recorded · Private title","time":999}]);
        s["fleet_review_times"] = json!({(OTHER):999});
        let untouched = one(&s, 1000);
        assert_eq!(untouched.updated_at, None);
        for at in [json!(0), json!(1001), json!("992")] {
            s["fleet_review_times"][AGENT] = at;
            assert_eq!(one(&s, 1001), untouched);
        }
        s["fleet_review_times"][AGENT] = json!(992);
        s["bindings"][0]["available"] = json!(false);
        let reviewed = one(&s, 1000);
        assert_eq!(reviewed.state, Phase::Idle);
        assert_eq!(reviewed.updated_at, Some(992));
        assert!(reviewed.project.is_none() && reviewed.done.is_none() && reviewed.total.is_none());
        s["time"] = json!(1002);
        assert_eq!(one(&s, 1002), reviewed);
        s["bindings"][0]["retry_at"] = json!(1004);
        let retrying = one(&s, 1003);
        assert_eq!(retrying.state, Phase::Waiting);
        assert_eq!(retrying.updated_at, Some(992));
        assert_eq!(one(&s, 1004), reviewed);
        assert_eq!(one(&s, 1017).updated_at, None);
        for (path, replacement, expected) in [
            ("/view/paused", json!(true), Phase::Paused),
            ("/contribution/enabled", json!(false), Phase::Paused),
            (
                "/contribution/provider_slots/local",
                json!(0),
                Phase::Paused,
            ),
            ("/projects/0/pending", json!(1), Phase::Unknown),
            ("/enrolled", json!(false), Phase::Blocked),
        ] {
            let mut changed = s.clone();
            *changed.pointer_mut(path).unwrap() = replacement;
            let row = one(&changed, 1002);
            assert_eq!((row.state, row.updated_at), (expected, None), "{path}");
        }
    }

    #[test]
    fn fleet_review_time_only_replaces_older_authored_activity() {
        let mut work = live();
        let working = one(&work, 1000);
        work["fleet_review_times"] = json!({(AGENT):992});
        assert_eq!(one(&work, 1000), working);
        work["jobs"] = json!([]);
        let orphan = one(&work, 1000);
        assert_eq!((orphan.state, orphan.updated_at), (Phase::Unknown, None));
        work["view"]["attempts"]["attempt"]["result"] = json!("result");
        work["view"]["candidates"] = json!({"result":candidate()});
        work["states"]["task"] = json!("completed");
        work["view"]["tasks"]["task"]["accepted"] = json!("result");
        let recent = one(&work, 1000);
        assert_eq!((recent.state, recent.updated_at), (Phase::Idle, Some(992)));
        assert!(recent.project.is_none() && recent.done.is_none() && recent.total.is_none());
        let mut other = snapshot("other-project");
        other["fleet_review_times"] = work["fleet_review_times"].take();
        both_orders(&work, &other, 1000, &recent);
        work["view"]["candidates"]["result"]["created"] = json!(998);
        let done = one(&work, 1000);
        assert_eq!((done.state, done.updated_at), (Phase::Completed, Some(998)));
        both_orders(&work, &other, 1000, &done);
        work["fleet_review_times"] = other["fleet_review_times"].clone();
        assert_eq!(one(&work, 1000), done);
    }

    #[test]
    fn review_requires_a_live_independent_and_current_seat() {
        let mut s = live();
        s["view"]["attempts"] = json!({});
        s["view"]["candidates"] = json!({"result":candidate()});
        s["states"]["task"] = json!("review");
        s["gates"]["result"] = json!("review");
        s["jobs"][0]["operation"] = json!({"kind":"review","candidate":"result"});
        assert_eq!(one(&s, 1000).state, Phase::Unknown);
        s["view"]["candidates"]["result"]["authors"] = json!([OTHER]);
        s["view"]["agents"][OTHER] = json!({"node":OTHER});
        assert_eq!(one(&s, 1000).state, Phase::Reviewing);
        let mut orphan = snapshot("other-project");
        claim(&mut orphan, true);
        orphan["jobs"] = s["jobs"].clone();
        both_orders(&orphan, &s, 1000, &one(&s, 1000));
        s["policy"]["public_reviews"] =
            json!({"operators":{(NODE):"group",(OTHER):"group"},"excluded":[]});
        assert_eq!(one(&s, 1000).state, Phase::Unknown);
        s["policy"]["public_reviews"]["operators"][OTHER] = json!("independent");
        assert_eq!(one(&s, 1000).state, Phase::Reviewing);
        for (path, replacement) in [
            ("/policy/public_reviews/excluded", json!(["group"])),
            ("/gates/result", json!("failed")),
            ("/view/candidates/result/reopened", json!(true)),
            ("/view/candidates/result/round", json!(2)),
            ("/view/candidates/result/reviews", json!({(AGENT):{}})),
        ] {
            let mut changed = s.clone();
            *changed.pointer_mut(path).unwrap() = replacement;
            assert_eq!(one(&changed, 1000).state, Phase::Unknown, "{path}");
        }
    }

    #[test]
    fn roster_limit_is_per_device_and_after_deduplication() {
        let mut s = snapshot(PROJECT);
        for n in 1..=128 {
            let id = format!("{n:064x}");
            let mut binding = s["bindings"][0].clone();
            binding["agent"] = json!(id);
            binding["id"] = json!(format!("binding-{n}"));
            binding["model"] = json!(format!("model-{n}"));
            let mut agent = s["view"]["agents"][AGENT].clone();
            agent["model"] = binding["model"].clone();
            s["view"]["agents"][&id] = agent;
            s["lifecycle"][&id] = json!({"id":id,"state":"connected"});
            s["bindings"].as_array_mut().unwrap().push(binding);
            if n == 9 || n == 127 {
                assert_eq!(project(&[s.clone(), s.clone()], 1000).unwrap().len(), n + 1);
            }
        }
        assert!(project(&[s], 1000).is_err());
    }
}
