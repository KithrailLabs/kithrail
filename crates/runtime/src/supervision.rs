//! A headless node can delegate observation and, separately, its existing
//! emergency stop. No RPC forwarding, resumption, configuration changes,
//! host identifiers, account details or project contents cross this path.
use super::*;
use kithrail_sync::supervision::{Capacity, Handler, Intent, Status, deadline};
use std::time::Instant;

#[cfg(test)]
mod tests;

const ACCOUNT: &str = "private-supervision/grants/v1";
const HISTORY: &str = "private-supervision/history/v1";
const MAX_GRANTS: usize = 32;
const MAX_AUDIT: usize = 128;
const WEEK_MINUTES: u16 = 10_080;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SupervisionRequest {
    List {},
    Grant {
        project: Id,
        controller: Id,
        minutes: u16,
        allow_stop: bool,
        approve: Option<Id>,
    },
    Revoke {
        project: Id,
        controller: Id,
        expected: Id,
    },
    Inspect {
        project: Id,
        device: Id,
    },
    Stop {
        project: Id,
        device: Id,
        approve: Option<Id>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Permit {
    id: Id,
    policy: Id,
    project: Id,
    target: Id,
    controller: Id,
    issued_at: u64,
    expires_at: u64,
    allow_stop: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Audit {
    at: u64,
    project: Id,
    controller: Id,
    event: Event,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Event {
    Granted,
    Revoked,
    StopRequested,
    Stopped,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    permits: Map<Permit>,
    history: Vec<Audit>,
}

struct Confirmation {
    expected: Id,
    expires: u64,
    deadline: Instant,
}

impl Confirmation {
    fn new(context: &str, expires: u64, at: u64) -> (Self, Id) {
        let answer = digest(&("private-supervision/confirm/v1", context, id()));
        (
            Self {
                expected: digest(&(context, &answer)),
                expires,
                deadline: Instant::now() + Duration::from_secs(expires.saturating_sub(at)),
            },
            answer,
        )
    }
    fn matches(&self, context: &str, answer: &str, at: u64) -> bool {
        valid_hash(answer)
            && at < self.expires
            && Instant::now() < self.deadline
            && self.expected == digest(&(context, answer))
    }
}

/// Confirmation material deliberately disappears on restart. The encrypted
/// permit, stop and audit history survive an ordinary daemon restart.
#[derive(Default)]
pub(super) struct Gate {
    grant: Option<Confirmation>,
    stops: Map<(Confirmation, CancellationToken)>,
    recent: Map<Vec<(Id, Instant)>>,
}

impl Gate {
    // A signed frame can remain fresh across 30 seconds of clock skew in
    // either direction. Bound memory independently for each active permit.
    fn admit(&mut self, key: &str, nonce: &str) -> Result<()> {
        let recent = self.recent.entry(key.to_owned()).or_default();
        recent.retain(|(_, time)| time.elapsed() < Duration::from_secs(61));
        ensure!(
            valid_hash(nonce) && recent.len() < 64 && !recent.iter().any(|(seen, _)| seen == nonce),
            "repeated or excessive supervision requests"
        );
        recent.push((nonce.to_owned(), Instant::now()));
        Ok(())
    }
}

fn slot(project: &str, controller: &str) -> Id {
    digest(&("private-supervision/slot/v1", project, controller))
}

impl Book {
    fn load(db: &Store) -> Result<Self> {
        Ok(Self {
            permits: db.local(ACCOUNT)?.unwrap_or_default(),
            history: db.local(HISTORY)?.unwrap_or_default(),
        })
    }
    fn record(&mut self, db: &Store, p: &Permit, event: Event) -> Result<()> {
        self.history.insert(
            0,
            Audit {
                at: now(),
                project: p.project.clone(),
                controller: p.controller.clone(),
                event,
            },
        );
        self.history.truncate(MAX_AUDIT);
        db.set_local_batch(&[
            (ACCOUNT, json!(self.permits)),
            (HISTORY, json!(self.history)),
        ])
    }
}

impl Permit {
    fn check(&self, db: &Store, at: u64) -> Result<()> {
        let ch = db.charter(&self.project)?;
        ensure!(
            self.target == db.identity().id()
                && self.policy == ch.head()
                && self.issued_at <= at
                && at < self.expires_at
                && self.expires_at - self.issued_at <= u64::from(WEEK_MINUTES) * 60
                && self.expires_at <= deadline(&ch, &self.target, &self.controller, at)?,
            "expired or superseded supervision grant"
        );
        Ok(())
    }
}

impl Runtime {
    pub(super) async fn supervise(&self, request: SupervisionRequest) -> Result<Value> {
        use SupervisionRequest::*;
        match request {
            Inspect { project, device } => {
                self.query_peer(project, device, Intent::Inspect {}).await
            }
            Stop {
                project,
                device,
                approve,
            } => {
                let intent = match approve {
                    None => Intent::PreviewStop {},
                    Some(approval) => {
                        ensure!(valid_hash(&approval), "inspect a fresh stop request first");
                        Intent::Stop { approval }
                    }
                };
                self.query_peer(project, device, intent).await
            }
            local => self.local_supervision(local),
        }
    }

    async fn query_peer(&self, project: Id, device: Id, intent: Intent) -> Result<Value> {
        ensure!(
            valid_hash(&device)
                && !self.machine.lock().review_required()
                && self.db.pending(&project)? == 0,
            "check the operator group and synchronize first"
        );
        let peer = self.peer.as_ref().context("peer networking is disabled")?;
        let preview = matches!(&intent, Intent::PreviewStop {});
        let signed = peer.supervise(&project, &device, intent).await?;
        let mut result = json!({"receipt":signed});
        if preview {
            result["effect"] = json!(
                "Stop all local work on the selected computer, including other projects, farm assignments and active setup. The device owner must resume locally."
            );
        }
        Ok(result)
    }

    fn local_supervision(&self, request: SupervisionRequest) -> Result<Value> {
        let mut gate = self.supervision.lock();
        let mut book = Book::load(&self.db)?;
        let target = self.db.identity().id();
        let at = now();
        match request {
            SupervisionRequest::List {} => {
                let grants: Vec<_> = book
                    .permits
                    .values()
                    .map(|entry| {
                        json!({"id":entry.id,"project":entry.project,"controller":entry.controller,
                        "allow_stop":entry.allow_stop,"expires_at":entry.expires_at,
                        "active":entry.check(&self.db,at).is_ok()})
                    })
                    .collect();
                Ok(json!({"device":target,"grants":grants,"history":book.history}))
            }
            SupervisionRequest::Revoke {
                project,
                controller,
                expected,
            } => {
                let key = slot(&project, &controller);
                let old = book
                    .permits
                    .remove(&key)
                    .context("no such supervision grant")?;
                ensure!(
                    old.id == expected,
                    "grant changed. Inspect the current list"
                );
                gate.stops.remove(&key);
                gate.recent.remove(&key);
                gate.grant = None;
                book.record(&self.db, &old, Event::Revoked)?;
                self.bump("");
                Ok(json!({"revoked":true}))
            }
            SupervisionRequest::Grant {
                project,
                controller,
                minutes,
                allow_stop,
                approve,
            } => {
                ensure!(
                    valid_hash(&controller)
                        && (1..=WEEK_MINUTES).contains(&minutes)
                        && !self.machine.lock().review_required()
                        && self.db.pending(&project)? == 0,
                    "synchronize first and specify one to 10,080 minutes"
                );
                let charter = self.db.charter(&project)?;
                let policy = charter.head();
                let limit = deadline(&charter, &target, &controller, at)?;
                let expires_at = at.saturating_add(u64::from(minutes) * 60);
                ensure!(
                    expires_at <= limit,
                    "shorten the grant to fit both memberships"
                );
                let key = slot(&project, &controller);
                let old = book.permits.get(&key).map(|p| p.id.clone());
                let scope = digest(&(
                    "supervision-grant/v1",
                    &target,
                    &project,
                    &controller,
                    &policy,
                    minutes,
                    allow_stop,
                    &old,
                ));
                let Some(approval) = approve else {
                    let until = limit.min(at.saturating_add(300));
                    let (prompt, approval) = Confirmation::new(&scope, until, at);
                    gate.grant = Some(prompt);
                    return Ok(
                        json!({"target":target,"controller":controller,"project":project,
                        "policy":policy,"minutes":minutes,"allow_stop":allow_stop,"replaces":old,
                        "approve_before":until,"approval":approval,
                        "effect":if allow_stop {
                            "Allow this device to see capacity and project job counts and stop all work on this computer. Only the local owner can resume."
                        } else {"Allow this device to see capacity and project job counts only."}}),
                    );
                };
                let prompt = gate
                    .grant
                    .take()
                    .context("review a new device grant first")?;
                ensure!(
                    prompt.matches(&scope, &approval, at),
                    "scope changed or preview expired"
                );
                let permit = Permit {
                    id: digest(&("supervision-permit/v1", scope, id())),
                    target,
                    policy,
                    project,
                    controller,
                    issued_at: at,
                    expires_at,
                    allow_stop,
                };
                permit.check(&self.db, at)?;
                book.permits.retain(|_, g| g.expires_at > at);
                gate.stops.retain(|name, _| book.permits.contains_key(name));
                gate.recent
                    .retain(|name, _| book.permits.contains_key(name));
                gate.stops.remove(&key);
                book.permits.insert(key, permit.clone());
                ensure!(
                    book.permits.len() <= MAX_GRANTS,
                    "revoke unused supervision grants first"
                );
                book.record(&self.db, &permit, Event::Granted)?;
                self.bump("");
                Ok(json!({"grant":permit}))
            }
            _ => bail!("not a local operation"),
        }
    }

    fn supervision_capacity(&self, project: &str) -> Result<(Capacity, u16)> {
        let v = self.access(project)?;
        let state = self.state.lock();
        let rules = &state.settings.contribution;
        let project_jobs = state
            .jobs
            .values()
            .filter(|job| job.project == project)
            .count();
        let capacity = if !rules.enabled {
            if state.jobs.is_empty() && state.installation.is_none() {
                Capacity::Disabled
            } else {
                Capacity::Draining
            }
        } else if v.paused {
            Capacity::Paused
        } else if !state
            .settings
            .projects
            .get(project)
            .is_some_and(|a| a.covers(&v))
        {
            Capacity::Unassigned
        } else if state.installation.is_some() || state.jobs.len() >= usize::from(rules.slots) {
            Capacity::Busy
        } else if !state.focus.policy.projects.includes(project)
            || !state.fresh_reading(now())
            || rules.blocked(&state.health, now(), true).is_some()
            || !self.db.compute_available()?
        {
            Capacity::Waiting
        } else {
            Capacity::Available
        };
        Ok((capacity, u16::try_from(project_jobs)?))
    }
}

impl Handler for Runtime {
    fn receive_supervision(
        &self,
        project: &str,
        policy: &str,
        controller: &str,
        nonce: &str,
        intent: Intent,
    ) -> Result<Status> {
        let mut gate = self.supervision.lock();
        let mut book = Book::load(&self.db)?;
        let key = slot(project, controller);
        let permit = book
            .permits
            .get(&key)
            .context("supervision not enabled")?
            .clone();
        let at = now();
        ensure!(
            !self.stop.is_cancelled()
                && !self.machine.lock().review_required()
                && permit.project == project
                && permit.policy == policy
                && permit.controller == controller
                && self.db.pending(project)? == 0,
            "inactive supervision scope"
        );
        permit.check(&self.db, at)?;
        gate.admit(&key, nonce)?;
        let mut approval = None;
        let mut approve_before = None;
        match intent {
            Intent::Inspect {} => {}
            Intent::PreviewStop {} => {
                ensure!(permit.allow_stop, "read-only grant");
                let until = permit.expires_at.min(at.saturating_add(60));
                let (prompt, answer) = Confirmation::new(&permit.id, until, at);
                gate.stops
                    .insert(key, (prompt, self.state.lock().configuration.child_token()));
                approval = Some(answer);
                approve_before = Some(until);
            }
            Intent::Stop { approval: answer } => {
                ensure!(permit.allow_stop, "read-only grant");
                let (prompt, configuration) = gate
                    .stops
                    .remove(&key)
                    .context("inspect a fresh stop request first")?;
                ensure!(
                    !configuration.is_cancelled() && prompt.matches(&permit.id, &answer, at),
                    "stop confirmation expired or changed"
                );
                book.record(&self.db, &permit, Event::StopRequested)?;
                permit.check(&self.db, now())?;
                self.stop_local()?;
                book.record(&self.db, &permit, Event::Stopped)?;
                self.activity("","A delegated device issued the emergency stop. Review local supervision history before resuming.",true);
            }
        }
        let (capacity, project_jobs) = self.supervision_capacity(project)?;
        Ok(Status {
            capacity,
            project_jobs,
            expires_at: permit.expires_at,
            can_stop: permit.allow_stop,
            approval,
            approve_before,
        })
    }
}
