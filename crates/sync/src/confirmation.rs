//! Optional, challenge-bound acknowledgements. They say which controls a
//! device projected and which encrypted objects it reported holding. They
//! convey no execution grant and are never an input to a publication gate.
use super::*;
use kithrail_core::{View, digest};
use kithrail_identity::Signed;

const DOMAIN: &str = "kithrail/sync-confirmation/v1";
const REFRESH: u64 = 300;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Observation {
    project: Id,
    policy: Id,
    author: Id,
    recipient: Id,
    nonce: Id,
    control: Id,
    objects: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checked: Option<u64>,
}
pub(super) type Statement = Signed<Observation>;

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    received: u64,
    statement: Statement,
}

#[derive(Clone, Debug, Serialize)]
pub struct Confirmation {
    pub received: u64,
    pub current_control: bool,
    pub matching_inventory: bool,
    pub receipt: Id,
    pub checked: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Integrity {
    pub project: Id,
    pub policy: Id,
    pub objects: Id,
    pub files: usize,
    pub bytes: u64,
    pub checked: u64,
}

fn audit_key(project: &str) -> String {
    format!("checked-inventory/{project}")
}

fn audit(db: &Store, p: &str, policy: &str, objects: &str) -> Option<Integrity> {
    db.local::<Integrity>(&audit_key(p))
        .ok()
        .flatten()
        .filter(|a| {
            a.project == p && a.policy == policy && a.objects == objects && a.checked <= now()
        })
}

/// Read each referenced artifact through the authenticated decryption path.
/// Only a complete, unchanged set earns a mark. A reference by itself, an
/// incomplete sync or a concurrent policy change cannot pass the check.
pub fn verify_holdings(db: &Store, project: &str, cancel: impl Fn() -> bool) -> Result<Integrity> {
    let ch = db.charter(project)?;
    ch.current().grant(&db.identity().id(), now())?;
    let refs = db.references(project)?;
    ensure!(!refs.is_empty(), "no referenced files to verify");
    db.remove_local(&audit_key(project))?;
    let mut bytes = 0u64;
    for key in &refs {
        ensure!(!cancel(), "evidence check cancelled");
        let data = db
            .get(project, key)
            .with_context(|| format!("evidence {key} missing or unreadable"))?;
        bytes = bytes.saturating_add(data.len() as u64);
    }
    ensure!(
        !cancel() && db.charter(project)?.head() == ch.head() && db.references(project)? == refs,
        "evidence or policy changed during verification. Run the check again"
    );
    let check = Integrity {
        project: project.into(),
        policy: ch.head(),
        objects: digest(&refs),
        files: refs.len(),
        bytes,
        checked: now(),
    };
    db.set_local(&audit_key(project), &check)?;
    Ok(check)
}

pub fn last_integrity(db: &Store, view: &View) -> Option<Integrity> {
    let ch = db.charter(&view.project).ok()?;
    ch.current().grant(&db.identity().id(), now()).ok()?;
    audit(db, &view.project, &ch.head(), &digest(&Store::live(view)))
}

pub(super) fn control(view: &View) -> Id {
    digest(&(
        "controls/v1",
        &view.project,
        view.epoch,
        view.paused,
        view.project_paused,
        view.organization_paused,
        &view.project_control,
        &view.organization_control,
    ))
}

fn key(project: &str) -> String {
    format!("sync-confirmations/{project}")
}

impl Inventory {
    pub(super) fn confirm(&self, db: &Store, recipient: &str, nonce: Id) -> Statement {
        let me = db.identity();
        let objects = digest(&self.available_ids().collect::<Vec<_>>());
        let checked = audit(db, &self.project, &self.policy, &objects).map(|a| a.checked);
        me.sign(
            DOMAIN,
            Observation {
                project: self.project.clone(),
                policy: self.policy.clone(),
                author: me.id(),
                recipient: recipient.to_owned(),
                nonce,
                control: self.control.clone(),
                objects,
                checked,
            },
        )
    }
}

fn valid(db: &Store, ch: &Charter, endpoint: &str, statement: &Statement) -> bool {
    let o = &statement.value;
    let me = db.identity().id();
    o.recipient == me
        && o.author != me
        && o.policy == ch.head()
        && o.project == ch.current().project
        && valid_hash(&o.nonce)
        && valid_hash(&o.objects)
        && valid_hash(&o.control)
        && ch
            .current()
            .grant(&o.author, now())
            .is_ok_and(|g| g.device.endpoint == endpoint)
        && statement.verify(DOMAIN, &o.author).is_ok()
}

impl Server {
    pub(super) fn remember_confirmation(
        &self,
        ch: &Charter,
        endpoint: &str,
        nonce: &str,
        statement: Statement,
    ) -> Result<()> {
        ensure!(
            statement.value.nonce == nonce && valid(&self.db, ch, endpoint, &statement),
            "invalid sync confirmation"
        );
        let _guard = self
            .peer_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("peer book unavailable"))?;
        let o = &statement.value;
        ensure!(
            self.db.charter(&o.project)?.head() == o.policy,
            "stale confirmation"
        );
        let name = key(&o.project);
        let mut entries: Map<Stored> = self.db.local(&name)?.unwrap_or_default();
        let received = now();
        if entries.get(&o.author).is_some_and(|old| {
            let v = &old.statement.value;
            old.received <= received
                && received - old.received < REFRESH
                && v.control == o.control
                && v.policy == o.policy
                && v.objects == o.objects
                && v.checked == o.checked
        }) {
            return Ok(());
        }
        entries.retain(|id, x| {
            x.statement.value.policy == o.policy && ch.current().grant(id, received).is_ok()
        });
        entries.insert(
            o.author.clone(),
            Stored {
                received,
                statement,
            },
        );
        self.db.set_local(&name, &entries)
    }
}

/// Only report exact coverage of the *current* referenced set. Receiving a
/// new decision, revocation, snapshot or rerun can invalidate an older mark.
/// The receipt time is local. Remote clock skew cannot extend a lease.
pub fn confirmations(db: &Store, v: &View) -> Result<Map<Confirmation>> {
    let ch = db.charter(&v.project)?;
    let policy = ch.current();
    policy.grant(&db.identity().id(), now())?;
    ensure!(policy.epoch == v.epoch, "policy changed during inspection");
    let Some(entries) = db.local::<Map<Stored>>(&key(&v.project))? else {
        return Ok(Map::new());
    };
    let references = Store::live(v);
    let expected = digest(&references);
    let controls = control(v);
    let mut confirmed = Map::new();
    for (author, saved) in entries {
        let Ok(grant) = policy.grant(&author, now()) else {
            continue;
        };
        let s = &saved.statement;
        if saved.received > now()
            || s.value.author != author
            || !valid(db, &ch, &grant.device.endpoint, s)
        {
            continue;
        }
        confirmed.insert(
            author,
            Confirmation {
                received: saved.received,
                current_control: s.value.control == controls
                    && (v.project_control.is_some() || v.organization_control.is_some()),
                matching_inventory: !references.is_empty() && s.value.objects == expected,
                checked: s
                    .value
                    .checked
                    .filter(|_| !references.is_empty() && s.value.objects == expected),
                receipt: s.hash(),
            },
        );
    }
    Ok(confirmed)
}
