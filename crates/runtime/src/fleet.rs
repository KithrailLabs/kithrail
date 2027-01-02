//! Optional read-only owner status. No relay, project grant, task control or
//! transaction can be obtained from this view. The book never leaves SQLCipher.
use super::*;
use kithrail_fleet::{Agent, Device as Station, Fleet, Kind::Computer, projection};

const KEY: &str = "private-workforce/v1";

// Only attribute a vote actually reflected in this project's projection.
// The event, not its free-form summary or the candidate creation time, owns
// the timestamp. A rejection is activity too. No decision leaves this node.
pub(super) fn local_review<'a>(
    view: &View,
    node: &str,
    record: &'a kithrail_identity::Record,
    hash: &str,
    now: u64,
) -> Option<&'a str> {
    let event = &record.value;
    let Action::Review {
        candidate,
        reviewer,
        approve,
        blocking,
        ..
    } = &event.action
    else {
        return None;
    };
    let change = view.candidates.get(candidate)?;
    let vote = change.reviews.get(reviewer)?;
    (event.author == node
        && event.project == view.project
        && event.epoch == view.epoch
        && (1..=now).contains(&event.time)
        && !view.conflicts.contains_key(hash)
        && view.agents.get(reviewer)?.node == node
        && change.epoch == view.epoch
        && !change.authors.contains(reviewer)
        && vote.reviewer == *reviewer
        && vote.approve == *approve
        && vote.blocking == *blocking
        && record.verify("event", node).is_ok())
    .then_some(reviewer.as_str())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum FleetRequest {
    Status {},
    Prepare {},
    Enable {
        receipt: String,
        chain_id: u64,
        address: String,
    },
    Disable {},
    Block {
        id: String,
    },
}

impl Runtime {
    pub fn fleet_direct(&self) -> bool {
        !self.stop.is_cancelled()
            && self.peer.as_ref().is_some_and(|p| !p.loopback_only())
            && !self.machine.lock().review_required()
    }

    /// Consent changes wake the transport even when no service is active.
    /// Receiving status never mutates project history or wakes a worker.
    pub fn fleet_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.fleet_revision.subscribe()
    }
    fn fleet_changed(&self) {
        self.fleet_revision.send_modify(|v| *v = v.wrapping_add(1));
    }

    // Call while holding reward_gate, including during wallet changes.
    pub(super) fn clear_fleet(&self) -> Result<()> {
        self.db.remove_local(KEY)?;
        self.fleet_changed();
        Ok(())
    }

    pub(super) fn change_fleet_owner(&self, chain: u64, address: &str) -> Result<()> {
        if self
            .db
            .local::<Fleet>(KEY)?
            .is_some_and(|f| !f.matches_account(chain, address))
        {
            self.clear_fleet()?;
        }
        Ok(())
    }

    fn fleet_identity(&self) -> Result<Station> {
        Station::new(&self.db.identity().workforce()).map_err(anyhow::Error::msg)
    }

    fn compatible_fleet(&self, book: &Fleet) -> Result<()> {
        if let Some((chain, address)) = self.workforce_account()? {
            ensure!(
                book.matches_account(chain, &address),
                "The workforce belongs to a different account."
            );
        }
        Ok(())
    }

    // Dashboard collection may access other stores. Do not hold reward_gate
    // while reading it. Re-read consent after this potentially slow work.
    fn fleet_agents(&self) -> Result<Vec<Agent>> {
        let first = self.fleet_dashboard(None)?;
        let projects = first["projects"]
            .as_array()
            .context("Project list unavailable.")?
            .iter()
            .filter_map(|p| p["id"].as_str())
            .filter(|id| first["view"]["project"].as_str() != Some(id))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut snapshots = vec![first];
        for p in projects {
            ensure!(!self.stop.is_cancelled(), "Node stopping.");
            let selected = self.fleet_dashboard(Some(&p))?;
            ensure!(
                selected["view"]["project"] == p,
                "Project access changed. Refresh the workforce."
            );
            snapshots.push(selected);
        }
        projection::project(&snapshots, now()).map_err(anyhow::Error::msg)
    }

    // Hold reward_gate. Never return an expired report as current after
    // a clock correction, including when the daemon has been restarted.
    fn read_fleet(&self, at: u64) -> Result<Fleet> {
        let mut book = self.db.local::<Fleet>(KEY)?.unwrap_or_default();
        if book.retire_expired(at) {
            self.db.set_local(KEY, &book)?;
        }
        Ok(book)
    }

    fn fleet_view(&self) -> Result<Value> {
        let device = self.fleet_identity()?;
        let (enabled, revision) = {
            let _lock = self.reward_gate.lock();
            let at = now();
            let book = self.read_fleet(at)?;
            let enabled = book.enabled(&device, Computer, at);
            if enabled {
                self.compatible_fleet(&book)?;
            }
            (enabled, *self.fleet_revision.borrow())
        };
        let agents = if enabled {
            self.fleet_agents()?
        } else {
            vec![]
        };
        let _lock = self.reward_gate.lock();
        ensure!(
            revision == *self.fleet_revision.borrow(),
            "Workforce changed. Refresh to view."
        );
        let at = now();
        let book = self.read_fleet(at)?;
        let mut v = serde_json::to_value(
            book.view(&device, Computer, at, agents)
                .map_err(anyhow::Error::msg)?,
        )?;
        v["direct"] = json!(self.fleet_direct());
        Ok(v)
    }

    pub(super) fn fleet(&self, request: FleetRequest) -> Result<Value> {
        use FleetRequest::*;
        if matches!(request, Status {}) {
            return self.fleet_view();
        }
        let lock = self.reward_gate.lock();
        if matches!(request, Disable {}) {
            self.clear_fleet()?;
            drop(lock);
            return self.fleet_view();
        }
        let device = self.fleet_identity()?;
        let mut book = self.read_fleet(now())?;
        match request {
            Prepare {} => {
                self.workforce_account()?;
                book.prepare(&device, Computer, now())
                    .map_err(anyhow::Error::msg)?;
            }
            Enable {
                receipt,
                chain_id,
                address,
            } => {
                book.enable(
                    &device,
                    Computer,
                    &receipt,
                    now(),
                    Some((chain_id, &address)),
                )
                .map_err(anyhow::Error::msg)?;
                self.compatible_fleet(&book)?;
            }
            Block { id } => book
                .block(&device, Computer, now(), &id)
                .map_err(anyhow::Error::msg)?,
            Disable {} | Status {} => unreachable!(),
        }
        self.db.set_local(KEY, &book)?;
        self.fleet_changed();
        drop(lock);
        self.fleet_view()
    }

    fn active_fleet(&self, device: &Station) -> Result<Fleet> {
        ensure!(self.fleet_direct(), "Direct networking is off.");
        let at = now();
        let book = self.read_fleet(at)?;
        ensure!(book.enabled(device, Computer, at), "No active workforce.");
        self.compatible_fleet(&book)?;
        Ok(book)
    }

    pub fn fleet_ready(&self) -> bool {
        let _lock = self.reward_gate.lock();
        self.fleet_identity()
            .and_then(|d| self.active_fleet(&d))
            .is_ok()
    }

    pub fn fleet_publish(&self) -> Result<(u64, String)> {
        let device = self.fleet_identity()?;
        let (revision, sharing) = {
            let _lock = self.reward_gate.lock();
            let book = self.active_fleet(&device)?;
            (*self.fleet_revision.borrow(), book.has_recipient(now()))
        };
        let agents = if sharing {
            self.fleet_agents()?
        } else {
            vec![]
        };
        let _lock = self.reward_gate.lock();
        ensure!(
            revision == *self.fleet_revision.borrow(),
            "Consent changed."
        );
        let book = self.active_fleet(&device)?;
        let at = now();
        ensure!(
            sharing || !book.has_recipient(at),
            "New device arrived. Refresh."
        );
        Ok((
            at,
            book.publish(&device, Computer, at, agents)
                .map_err(anyhow::Error::msg)?,
        ))
    }

    pub fn fleet_receive(&self, wire: &str) -> Result<()> {
        let _lock = self.reward_gate.lock();
        let device = self.fleet_identity()?;
        let mut book = self.active_fleet(&device)?;
        book.receive(&device, Computer, now(), wire)
            .map_err(anyhow::Error::msg)?;
        self.db.set_local(KEY, &book)
    }
}
