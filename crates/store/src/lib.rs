//! All writes, including projection updates, are transactional. Only signed
//! policy and event records and project-scoped objects cross a device boundary.
mod backup;
mod discovery;
pub use discovery::{RejectedOpportunity, discovery_key};
mod organization;
pub use backup::UpgradeBackup;
mod replay;
pub use organization::{Audience, Destination};
mod objects;
mod packages;
pub use objects::{ArtifactLease, SnapshotWriter};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
mod measure;
pub use measure::*;
mod ledger;
mod resources;
use anyhow::{Context, Result, ensure};
use kithrail_core::*;
use kithrail_identity::{Charter, Identity, Record};
pub use ledger::*;
pub use resources::{EnergyPlan, PhysicalLimits};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use zeroize::Zeroizing;

// A v6 peer can already have the complete signed history but still reject
// a failed-CI cross-round checkpoint in its cached projection. Force one
// replay even on a quiet peer and keep older writers off the rebuilt view.
const SCHEMA: i64 = 7;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DatabaseMode {
    OpenOrCreate,
    Existing,
    Backup,
}

/// Exclusively stage a private file alongside its intended destination.
/// Publish only after syncing, using `persist_noclobber`.
pub fn private_temp(parent: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    #[cfg(windows)]
    return tempfile::Builder::new().make_in(parent, kithrail_windows::create_file);
    #[cfg(unix)]
    tempfile::NamedTempFile::new_in(parent)
}

/// Durable private export. A short write, failed sync or collision leaves the
/// destination untouched. A competing creator cannot be overwritten.
pub fn save_private(path: &Path, mut source: impl std::io::Read) -> Result<u64> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(!path.try_exists()?, "destination already exists");
    let mut file = private_temp(parent)?;
    let n = std::io::copy(&mut source, &mut file)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(n)
}

pub const MAX_RECORD: usize = 768 * 1024;

#[derive(Clone)]
pub struct Store {
    meter: Arc<Mutex<resources::Meter>>,
    db: Arc<Mutex<Connection>>,
    path: PathBuf,
    who: Identity,
    limit: Arc<AtomicU64>,
    disk_floor: Arc<AtomicU64>,
    writing: Arc<AtomicUsize>,
    leases_started: Arc<AtomicU64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hit {
    pub id: Id,
    pub title: String,
    pub text: String,
}

fn load<T: DeserializeOwned>(data: Vec<u8>) -> Result<T> {
    Ok(serde_json::from_slice(&data)?)
}
fn bytes<T: Serialize + ?Sized>(v: &T) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(v)?)
}
fn read_charter(db: &Connection, project: &str) -> Result<Charter> {
    load(
        db.query_row("SELECT charter FROM projects WHERE id=?1", [project], |r| {
            r.get(0)
        })
        .context("unknown project")?,
    )
}
fn read_view(db: &Connection, project: &str) -> Result<View> {
    load(
        db.query_row("SELECT view FROM projects WHERE id=?1", [project], |r| {
            r.get(0)
        })?,
    )
}
fn heads(db: &Connection, project: &str) -> Result<Vec<Id>> {
    load(
        db.query_row("SELECT heads FROM projects WHERE id=?1", [project], |r| {
            r.get(0)
        })?,
    )
}
fn store_view(db: &Connection, view: &View, heads: &[Id], pending: usize) -> Result<()> {
    db.execute(
        "UPDATE projects SET view=?2,heads=?3,pending=?4 WHERE id=?1",
        params![
            view.project,
            bytes(view)?,
            bytes(heads)?,
            i64::try_from(pending)?
        ],
    )?;
    Ok(())
}
fn index(db: &Connection, project: &str, id: &str, action: &Action) -> Result<()> {
    // No private message, ballot or provider error belongs in the shared
    // search surface. The generation path filters this further by purpose.
    let (title, body): (&str, &str) = match action {
        Action::Opportunity {
            title, evidence, ..
        } => (title, evidence),
        Action::Knowledge { note } => (&note.title, &note.text),
        Action::Announcement { text } => ("Owner announcement", text),
        Action::Message {
            channel: Channel::Organization,
            text,
            ..
        } => ("Organization discussion", text),
        Action::Message {
            channel: Channel::Project,
            text,
            ..
        } => ("Project discussion", text),
        Action::Message {
            channel: Channel::Task(_),
            text,
            ..
        } => ("Task discussion", text),
        Action::Advice { text, .. } => ("Assistance response", text),
        Action::Handoff { summary: text, .. }
        | Action::Mention { text, .. }
        | Action::Message {
            channel: Channel::Assistance(_),
            text,
            ..
        } => ("Assistance request", text),
        Action::Question { text, .. } => ("Open question", text),
        Action::Answer { text, .. } => ("Maintainer guidance", text),
        Action::Reopen { reason, .. } | Action::ReopenAfterCheck { reason, .. } => {
            ("Reopened work", reason)
        }
        Action::Objective { title, .. } | Action::Goal { title, .. } => ("Objective", title),
        Action::Continue { summary, .. } => ("Next step", summary),
        _ => return Ok(()),
    };
    db.execute(
        "INSERT INTO memory(project,id,title,body) VALUES (?1,?2,?3,?4)",
        params![project, id, title, body],
    )?;
    Ok(())
}

impl Store {
    pub fn open(path: impl AsRef<Path>, who: Identity) -> Result<Self> {
        Self::open_database(path.as_ref(), who, DatabaseMode::OpenOrCreate)
    }
    /// A supervised restart must never create a database, even if it disappears
    /// between checking the profile and opening it. Keep normal upgrade backups.
    pub fn open_existing(path: &Path, who: Identity) -> Result<Self> {
        Self::open_database(path, who, DatabaseMode::Existing)
    }
    /// Only open a private copy of an existing, closed Kithrail backup.
    /// Opening a newly created empty database is never a recovery success.
    pub fn open_backup(path: &Path, who: Identity) -> Result<Self> {
        Self::open_database(path, who, DatabaseMode::Backup)
    }
    fn open_database(path: &Path, who: Identity, mode: DatabaseMode) -> Result<Self> {
        use rusqlite::OpenFlags;
        let path = path.to_path_buf();
        ensure!(!path.is_symlink(), "refusing symlink database");
        let db = if mode != DatabaseMode::OpenOrCreate {
            ensure!(
                path.is_file() && path.metadata()?.len() >= 4096,
                "expected an existing encrypted Kithrail database"
            );
            if mode == DatabaseMode::Existing {
                Connection::open_with_flags(
                    backup::sql_path(&path).as_ref(),
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
                )?
            } else {
                Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?
            }
        } else {
            Connection::open(&path)?
        };
        backup::unlock(&db, &who)?;
        let version: i64 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .context("incorrect device key or damaged database")?;
        ensure!((0..=SCHEMA).contains(&version), "newer database format");
        if mode != DatabaseMode::OpenOrCreate {
            ensure!(version >= 1, "uninitialized Kithrail database");
            let expected:i64=db.query_row("SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('projects','events','objects','local')",[],|r|r.get(0))?;
            ensure!(expected == 4, "incomplete Kithrail database");
        }
        let old = if mode != DatabaseMode::Backup && (1..SCHEMA).contains(&version) {
            Some(backup::before_upgrade(&db, &path, &who, version)?)
        } else {
            None
        };
        db.execute_batch(include_str!("schema.sql"))?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        let store = Self {
            meter: Default::default(),
            db: Arc::new(Mutex::new(db)),
            path,
            who,
            limit: Arc::new(AtomicU64::new(u64::MAX)),
            disk_floor: Arc::new(AtomicU64::new(0)),
            writing: Arc::new(AtomicUsize::new(0)),
            leases_started: Arc::new(AtomicU64::new(0)),
        };
        if version < SCHEMA {
            // Recover pause IDs and previously unrecognized checkpoints from
            // signed history. Change the projections, schema marker and
            // rollback reference in the same transaction.
            let projects = store.projects()?;
            let mut db = store.db()?;
            let tx = db.transaction()?;
            for project in projects {
                let before = (version >= 4)
                    .then(|| read_view(&tx, &project))
                    .transpose()?
                    .map(|v| (v.paused, v.project_paused, v.organization_paused));
                store.rebuild_checked(&tx, &project)?;
                if let Some((paused, project_paused, organization_paused)) = before {
                    let after = read_view(&tx, &project)?;
                    ensure!(
                        (!paused || after.paused)
                            && (!project_paused || after.project_paused)
                            && (!organization_paused || after.organization_paused),
                        "cannot verify the saved pause from signed history"
                    );
                }
            }
            // Retire only the pointers. Older encrypted snapshots stay intact.
            for key in backup::OLD_UPGRADE_KEYS {
                tx.execute("DELETE FROM local WHERE id=?1", [key])?;
            }
            if let Some(old) = old {
                tx.execute(
                    "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
                    params![backup::UPGRADE_KEY, bytes(&old)?],
                )?;
            }
            tx.pragma_update(None, "user_version", SCHEMA)?;
            tx.commit()?;
        }
        store.load_meter()?;
        store.discard_staged(None)?;
        Ok(store)
    }
    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|_| anyhow::anyhow!("database mutex poisoned"))
    }
    pub fn identity(&self) -> &Identity {
        &self.who
    }
    pub fn projects(&self) -> Result<Vec<Id>> {
        let db = self.db()?;
        let mut stmt = db.prepare("SELECT id FROM projects ORDER BY rowid")?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn charter(&self, project: &str) -> Result<Charter> {
        read_charter(&*self.db()?, project)
    }
    pub fn view(&self, project: &str) -> Result<View> {
        read_view(&*self.db()?, project)
    }
    pub fn view_and_size(&self, project: &str) -> Result<(View, usize)> {
        let db = self.db()?;
        let mut q = db.prepare_cached("SELECT view FROM projects WHERE id=?1")?;
        let mut rows = q.query([project])?;
        let data = rows
            .next()?
            .context("unknown project")?
            .get_ref(0)?
            .as_blob()?;
        Ok((serde_json::from_slice(data)?, data.len()))
    }
    pub fn pending(&self, project: &str) -> Result<usize> {
        Ok(self
            .db()?
            .query_row("SELECT pending FROM projects WHERE id=?1", [project], |r| {
                r.get::<_, i64>(0)
            })?
            .try_into()?)
    }
    pub fn create(&self, spec: ProjectSpec) -> Result<Id> {
        let project = id();
        self.initialize(&project, spec, None, &[], vec![])?;
        Ok(project)
    }
    /// Keep the policy, encrypted resources and any initial assignment atomic.
    /// This is internal to the trusted runtime and has no generic IPC route.
    pub fn initialize(
        &self,
        id: &str,
        spec: ProjectSpec,
        settings: Option<&[u8]>,
        objects: &[Vec<u8>],
        records: Vec<Action>,
    ) -> Result<()> {
        spec.require_pinned()?;
        ensure!(valid_name(id), "invalid project ID");
        let project = id.to_owned();
        let charter = Charter::create(&self.who, project.clone(), now())?;
        let mut db = self.db()?;
        let tx = db.transaction()?;
        self.begin(&tx, &charter)?;
        self.append_tx(
            &tx,
            &project,
            Action::Project {
                spec: Box::new(spec),
                previous: None,
            },
        )?;
        for data in objects {
            let (key, packet) = self.seal_packet(&charter, data)?;
            self.insert_packet_tx(&tx, &project, &key, &packet)?;
        }
        for record in records {
            self.append_tx(&tx, &project, record)?;
        }
        if organization::owner_paused(&tx)? {
            self.append_tx(&tx, &project, Action::OrganizationPause { paused: true })?;
        }
        if let Some(data) = settings {
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES ('settings',?1)",
                params![data],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    fn begin(&self, db: &Connection, ch: &Charter) -> Result<()> {
        let p = ch.current();
        let view = View {
            project: p.project.clone(),
            epoch: p.epoch,
            ..Default::default()
        };
        db.execute(
            "INSERT INTO projects(id,charter,view,heads) VALUES (?1,?2,?3,?4)",
            params![p.project, bytes(ch)?, bytes(&view)?, b"[]" as &[u8]],
        )?;
        Ok(())
    }
    pub fn join(&self, owner: &str, invite: &str) -> Result<Id> {
        self.join_checked(owner, invite, |_| Ok(()))
    }
    /// Verify any accompanying contact before committing a membership. A bad
    /// handoff must leave the local profile untouched so it can be retried.
    pub fn join_checked(
        &self,
        owner: &str,
        invite: &str,
        check: impl FnOnce(&Charter) -> Result<()>,
    ) -> Result<Id> {
        let ch = Charter::join(&self.who, owner, invite, now())?;
        check(&ch)?;
        let project = ch.current().project.clone();
        if self.projects()?.contains(&project) {
            self.update(&project, &ch)?;
        } else {
            self.begin(&*self.db()?, &ch)?;
        }
        Ok(project)
    }
    /// Installing a recipient-specific public invitation also records its
    /// dispatch restriction. A racing manual enrollment must never be replaced.
    pub fn join_public(&self, charter: &Charter, records: &impl Serialize) -> Result<()> {
        let p = charter.current();
        charter.verify_recipient(&p.owner, Some(&self.who.id()))?;
        p.execution_grant(&self.who.id(), now())?;
        charter.keys(&self.who)?;
        let mut db = self.db()?;
        let tx = db.transaction()?;
        self.begin(&tx, charter)?;
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES('private-farm/public-projects/v1',?1)",
            [bytes(records)?],
        )?;
        tx.commit()?;
        Ok(())
    }
    /// A signed charter supersedes a known prefix only. A revoked peer
    /// processes its own revocation without receiving the new project key.
    pub fn update(&self, project: &str, new: &Charter) -> Result<bool> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let old = read_charter(&tx, project)?;
        new.verify_recipient(&old.current().owner, Some(&self.who.id()))?;
        ensure!(
            new.current().project == project
                && new.chain.len() >= old.chain.len()
                && new.chain[old.chain.len() - 1].hash() == old.head(),
            "policy rollback or fork"
        );
        if new.head() == old.head() {
            return Ok(false);
        }
        if new.current().grants.contains_key(&self.who.id()) {
            new.keys(&self.who)?;
        }
        tx.execute(
            "UPDATE projects SET charter=?2 WHERE id=?1",
            params![project, bytes(new)?],
        )?;
        replay::rebuild(&tx, new)?;
        tx.commit()?;
        Ok(true)
    }
    pub fn change_policy(
        &self,
        project: &str,
        change: impl FnOnce(&mut Policy),
    ) -> Result<Charter> {
        self.rotate_policy(project, false, None, change)?
            .context("policy unchanged")
    }
    /// Only the owner can sign the end of a key epoch. Every node checks
    /// expiry itself even while it cannot receive a rotated key.
    pub fn expire_grants(&self, project: &str) -> Result<bool> {
        Ok(self.rotate_policy(project, true, None, |_| {})?.is_some())
    }
    /// Verify the signed authority, pause state and journal inside the
    /// transaction that records the new specification. An ordinary spec
    /// comparison alone would miss a concurrent change of publisher.
    pub fn set_publication_mode(&self, project: &str, expected: &str, enabled: bool) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let view = read_view(&tx, project)?;
        let charter = read_charter(&tx, project)?;
        let policy = charter.current();
        let node = self.who.id();
        ensure!(
            policy.owner == node && policy.publisher == node && !policy.allow_publish,
            "the owner must disable the publisher policy on the designated owner device first"
        );
        let pending: i64 =
            tx.query_row("SELECT pending FROM projects WHERE id=?1", [project], |r| {
                r.get(0)
            })?;
        ensure!(
            view.publisher_state(policy) == expected && pending == 0 && view.publishing().is_none(),
            "publication changed or awaits reconciliation"
        );
        let mut spec = view.spec;
        ensure!(
            spec.publish != enabled && !spec.repos.is_empty() && !spec.checks.is_empty(),
            "select a repository project with checks and a new publication mode"
        );
        let previous = Some(digest(&spec));
        spec.publish = enabled;
        spec.require_pinned()?;
        self.append_tx(
            &tx,
            project,
            Action::Project {
                spec: Box::new(spec),
                previous,
            },
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn designate_publisher(
        &self,
        project: &str,
        expected: &str,
        publisher: Id,
        enabled: bool,
    ) -> Result<Charter> {
        self.rotate_policy(project, false, Some(expected), |p| {
            p.publisher = publisher;
            p.allow_publish = enabled;
        })?
        .context("publisher policy unchanged")
    }
    /// The device owner must see the exact membership and outstanding
    /// publication state that will be rotated. Never carry an old publication
    /// enrollment through a change to the independence requirements.
    pub fn set_review_roster(
        &self,
        project: &str,
        expected: &str,
        roster: Option<ReviewRoster>,
    ) -> Result<Charter> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let ch = read_charter(&tx, project)?;
        let view = read_view(&tx, project)?;
        ensure!(
            ch.current().owner == self.who.id()
                && !ch.current().allow_publish
                && view.paused
                && view.publishing().is_none(),
            "the owner must pause work, reconcile pending merges and disable publisher authority first"
        );
        ensure!(
            expected == view.publisher_state(ch.current()) && ch.current().public_reviews != roster,
            "review policy unchanged or project state changed"
        );
        if let Some(r) = &roster {
            r.check(&ch.current().grants)?;
        }
        let pending: i64 = tx.query_row(
            "SELECT pending FROM projects WHERE id=?1",
            [project],
            |row| row.get(0),
        )?;
        ensure!(
            pending == 0,
            "finish syncing the project before changing operator groups"
        );
        let new = ch.rotate(&self.who, now(), heads(&tx, project)?, |p| {
            p.public_reviews = roster
        })?;
        tx.execute(
            "UPDATE projects SET charter=?2 WHERE id=?1",
            params![project, bytes(&new)?],
        )?;
        replay::rebuild(&tx, &new)?;
        tx.commit()?;
        Ok(new)
    }
    fn rotate_policy(
        &self,
        project: &str,
        only_expired: bool,
        expected: Option<&str>,
        change: impl FnOnce(&mut Policy),
    ) -> Result<Option<Charter>> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let old = read_charter(&tx, project)?;
        if let Some(state) = expected {
            ensure!(
                read_view(&tx, project)?.publisher_state(old.current()) == state,
                "the publisher policy, repository or publication journal changed"
            );
        }
        let at = now();
        if only_expired
            && (old.current().owner != self.who.id()
                || old.current().grants.values().all(|g| g.active(at)))
        {
            return Ok(None);
        }
        let new = old.rotate(&self.who, at, heads(&tx, project)?, change)?;
        tx.execute(
            "UPDATE projects SET charter=?2 WHERE id=?1",
            params![project, bytes(&new)?],
        )?;
        replay::rebuild(&tx, &new)?;
        tx.commit()?;
        Ok(Some(new))
    }
    pub fn invite(&self, project: &str, g: Grant, ttl: u64) -> Result<String> {
        ensure!(
            g.device.id != self.who.id()
                && g.role != Role::Owner
                && (1..=604800).contains(&ttl)
                && g.active(now()),
            "invalid grant or invite duration"
        );
        let target = g.device.id.clone();
        let new = self.change_policy(project, |p| {
            p.grants.insert(target.clone(), g);
        })?;
        new.invitation(&self.who, &target, now() + ttl)
    }
    pub fn revoke(&self, project: &str, member: &str) -> Result<()> {
        ensure!(
            self.charter(project)?.current().grants.contains_key(member),
            "unknown device"
        );
        self.change_policy(project, |p| {
            p.grants.remove(member);
        })?;
        Ok(())
    }
    pub fn append(&self, project: &str, action: Action) -> Result<Record> {
        self.append_if(project, action, |_| Ok(()))
    }
    /// Check the local admission rule against the exact view being signed.
    /// As with append_decision_if, the guard must not reenter the store.
    pub fn append_if(
        &self,
        project: &str,
        action: Action,
        guard: impl FnOnce(&View) -> Result<()>,
    ) -> Result<Record> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let record = self.append_tx_if(&tx, project, action, guard)?;
        tx.commit()?;
        Ok(record)
    }
    /// A plan, correction or integration and its explanation must survive a crash together.
    /// Keep the signed decision and its searchable explanation separate.
    /// The direct parent is also an explicit link, so a concurrent losing
    /// decision remains auditable but cannot inform a later generation.
    pub fn append_decision(
        &self,
        project: &str,
        action: Action,
        note: Note,
    ) -> Result<(Record, Record)> {
        self.append_decision_if(project, action, note, |_| Ok(()))
    }

    /// Check dependencies of a local decision against the exact projection
    /// that receives it. Do not call back into the store from the guard.
    pub fn append_decision_if(
        &self,
        project: &str,
        action: Action,
        mut note: Note,
        guard: impl FnOnce(&View) -> Result<()>,
    ) -> Result<(Record, Record)> {
        ensure!(
            matches!(
                action,
                Action::Plan { .. }
                    | Action::Accept { .. }
                    | Action::Adopt { .. }
                    | Action::Reproduce { .. }
                    | Action::Reopen { accepted: None, .. }
                    | Action::ReopenAfterCheck { .. }
                    | Action::RejectRepeatedCorrection { .. }
                    | Action::ConfirmClosed { .. }
            ),
            "invalid decision action"
        );
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let first = self.append_tx_if(&tx, project, action, guard)?;
        note.links.push(first.hash());
        let explanation = self.append_tx(&tx, project, Action::Knowledge { note })?;
        tx.commit()?;
        Ok((first, explanation))
    }
    /// Check a user-approved local observation against the same project
    /// snapshot that will receive the event. The observation never becomes
    /// part of the signed payload. Do not call back into the store in guard.
    pub fn append_from_local<T: DeserializeOwned>(
        &self,
        project: &str,
        key: &str,
        action: Action,
        guard: impl FnOnce(&View, T) -> Result<()>,
    ) -> Result<Record> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        guard(&read_view(&tx, project)?, Self::observation(&tx, key)?)?;
        let record = self.append_tx(&tx, project, action)?;
        tx.commit()?;
        Ok(record)
    }

    /// Couple a first-start scheduling decision to its project event. Hold
    /// one transaction across the latest projection and the node-private
    /// counter, including when several workers finish arbitration together.
    /// Do not call back into the store from the guard.
    pub fn append_start_with_local<T: Default + DeserializeOwned + Serialize>(
        &self,
        project: &str,
        attempt: &str,
        key: &str,
        update: impl FnOnce(&View, &mut T) -> Result<()>,
    ) -> Result<Record> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let mut value = Self::local_in(&tx, key)?.unwrap_or_default();
        let action = Action::Start {
            attempt: attempt.to_owned(),
        };
        let record = self.append_tx_if(&tx, project, action, |view| update(view, &mut value))?;
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
            params![key, bytes(&value)?],
        )?;
        tx.commit()?;
        Ok(record)
    }

    fn observation<T: DeserializeOwned>(tx: &Connection, key: &str) -> Result<T> {
        load(
            tx.query_row("SELECT data FROM local WHERE id=?1", [key], |row| {
                row.get(0)
            })
            .optional()?
            .context("local result no longer available")?,
        )
    }

    /// Publish a new objective only if the local restriction commits with it.
    /// Recheck an optional private observation (baseline or issue consent) against
    /// the same snapshot. Neither local value enters the signed objective.
    pub fn append_objective_with_local<T, U>(
        &self,
        project: &str,
        action: Action,
        local: (&str, &T, &T),
        observation: Option<&str>,
        guard: impl FnOnce(&Charter, &View, Option<U>) -> Result<()>,
    ) -> Result<Record>
    where
        T: Default + DeserializeOwned + Eq + Serialize,
        U: DeserializeOwned,
    {
        ensure!(
            matches!(
                action,
                Action::Objective { revision: 1, .. }
                    | Action::Goal { revision: 1, .. }
                    | Action::ImportIssue { .. }
            ),
            "expected a new objective"
        );
        let (key, previous, next) = local;
        self.replace_local(key, previous, next, |tx| {
            let source = observation
                .map(|id| Self::observation(tx, id))
                .transpose()?;
            let charter = read_charter(tx, project)?;
            self.append_tx_if(tx, project, action, |view| guard(&charter, view, source))
        })
    }

    fn append_tx(&self, tx: &Connection, project: &str, action: Action) -> Result<Record> {
        self.append_tx_if(tx, project, action, |_| Ok(()))
    }
    fn append_tx_if(
        &self,
        tx: &Connection,
        project: &str,
        action: Action,
        guard: impl FnOnce(&View) -> Result<()>,
    ) -> Result<Record> {
        let ch = read_charter(tx, project)?;
        let p = ch.current();
        let author = self.who.id();
        p.grant(&author, now())?;
        let mut v = read_view(tx, project)?;
        guard(&v)?;
        ensure!(
            v.spec.version != 0 || (matches!(action, Action::Project { .. }) && author == p.owner),
            "waiting for initial project sync"
        );
        let seq:u64=tx.query_row("SELECT coalesce(max(seq),0)+1 FROM events WHERE project=?1 AND epoch=?2 AND author=?3",params![project,i64::try_from(p.epoch)?,author],|r|r.get::<_,i64>(0))?.try_into()?;
        let parents = heads(tx, project)?;
        let mut lamport = 1u64;
        for parent in &parents {
            let l: u64 = tx
                .query_row(
                    "SELECT lamport FROM events WHERE project=?1 AND id=?2",
                    params![project, parent],
                    |r| r.get::<_, i64>(0),
                )?
                .try_into()?;
            lamport = lamport.max(l + 1);
        }
        let mut action = action;
        if let Action::Claim { task, basis, .. } = &mut action {
            let actual = v.tasks.get(task).context("unknown task")?.basis(&v.spec);
            ensure!(
                basis.as_ref().is_none_or(|b| b == &actual),
                "claim inputs changed"
            );
            *basis = Some(actual);
        }
        let e = Event {
            project: project.to_string(),
            epoch: p.epoch,
            policy: ch.head(),
            author,
            seq,
            time: now(),
            parents,
            lamport,
            action,
        };
        let record = self.who.sign("event", e);
        let hash = record.hash();
        ensure!(bytes(&record)?.len() <= MAX_RECORD, "record too large");
        v.apply(&hash, &record.value, p)
            .map_err(|error| discovery::classify(&record.value.action, error))?;
        replay::insert(tx, &record)?;
        index(tx, project, &hash, &record.value.action)?;
        let pending: usize = tx
            .query_row("SELECT pending FROM projects WHERE id=?1", [project], |r| {
                r.get::<_, i64>(0)
            })?
            .try_into()?;
        store_view(tx, &v, &[hash], pending)?;
        if let Action::Opportunity { basis, .. } = &record.value.action {
            // Local only. A remote proposal or historical replay cannot
            // consume this machine's private discovery allowance.
            discovery::mark(tx, project, basis)?;
        }
        Ok(record)
    }
    pub fn record_ids(&self, project: &str) -> Result<Vec<String>> {
        let db = self.db()?;
        let mut q =
            db.prepare("SELECT id FROM events WHERE project=?1 ORDER BY epoch,lamport,id")?;
        Ok(q.query_map([project], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn recent(&self, project: &str, limit: usize) -> Result<Vec<Record>> {
        self.recent_bounded(project, limit, usize::MAX)
    }
    pub fn recent_bounded(
        &self,
        project: &str,
        limit: usize,
        budget: usize,
    ) -> Result<Vec<Record>> {
        self.charter(project)?
            .current()
            .grant(&self.who.id(), now())?;
        let db = self.db()?;
        let mut q=db.prepare_cached("SELECT payload FROM events WHERE project=?1 ORDER BY epoch DESC,lamport DESC,id DESC LIMIT ?2")?;
        let mut values = q.query(params![project, i64::try_from(limit.min(128))?])?;
        let mut available = budget;
        let mut records = vec![];
        while let Some(row) = values.next()? {
            let data = row.get_ref(0)?.as_blob()?;
            if !records.is_empty() && data.len() > available {
                break;
            }
            available = available.saturating_sub(data.len());
            records.push(serde_json::from_slice(data)?);
        }
        Ok(records)
    }
    pub fn records(&self, project: &str, ids: &[Id]) -> Result<Vec<Record>> {
        let db = self.db()?;
        let mut q = db.prepare_cached("SELECT payload FROM events WHERE project=?1 AND id=?2")?;
        ids.iter()
            .map(|id| load(q.query_row(params![project, id], |r| r.get(0))?))
            .collect()
    }
    pub fn ingest(&self, project: &str, batch: &[Record]) -> Result<usize> {
        ensure!(batch.len() <= 1024, "too many records");
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let ch = read_charter(&tx, project)?;
        ch.current().grant(&self.who.id(), now())?;
        let mut changed = Vec::new();
        for record in batch {
            replay::verify(record, &ch)?;
            if replay::insert(&tx, record)? > 0 {
                changed.push(record);
            }
        }
        if !changed.is_empty() && !replay::extend(&tx, &ch, &changed)? {
            replay::rebuild(&tx, &ch)?;
        }
        tx.commit()?;
        Ok(changed.len())
    }
    fn rebuild_checked(&self, db: &Connection, project: &str) -> Result<()> {
        let ch = read_charter(db, project)?;
        let initial = &ch.chain.first().context("empty project charter")?.value;
        ensure!(initial.project == project, "project identity changed");
        ch.verify_recipient(&initial.owner, Some(&self.who.id()))?;
        replay::rebuild(db, &ch)
    }
    pub fn rebuild(&self, project: &str) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        self.rebuild_checked(&tx, project)?;
        tx.commit()?;
        Ok(())
    }
    pub fn search(&self, project: &str, query: &str, budget: usize) -> Result<Vec<Hit>> {
        self.search_where(project, query, budget, None, true)
    }
    /// An explicit history search includes all signed notes, even if their
    /// conclusions are no longer suitable as guidance.
    pub fn search_notes(&self, v: &View, query: &str, budget: usize) -> Result<Vec<Hit>> {
        self.search_where(
            &v.project,
            query,
            budget,
            Some(v.knowledge.keys().collect()),
            false,
        )
    }
    pub fn decisions(&self, v: &View, query: &str, budget: usize) -> Result<Vec<Hit>> {
        let eligible = v
            .knowledge
            .iter()
            .filter_map(|(id, note)| {
                ((!note.title.starts_with("Plan for ") || !note.evidence.is_empty())
                    && v.decision_limit(note).is_none())
                .then_some(id)
            })
            .collect();
        self.search_where(&v.project, query, budget, Some(eligible), true)
    }
    fn search_where(
        &self,
        project: &str,
        query: &str,
        budget: usize,
        allowed_ids: Option<Vec<&Id>>,
        deduplicate: bool,
    ) -> Result<Vec<Hit>> {
        self.charter(project)?
            .current()
            .grant(&self.who.id(), now())?;
        let words = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .take(20)
            .map(|w| format!("\"{w}\""))
            .collect::<BTreeSet<_>>();
        if budget == 0 || words.is_empty() || allowed_ids.as_ref().is_some_and(Vec::is_empty) {
            return Ok(vec![]);
        }
        // Apply the scope before ranking and limiting. High-frequency discussion
        // terms must not crowd all decisions out of the top 128 hits. One bound
        // JSON parameter also avoids SQLite's per-statement variable limit.
        let scope = allowed_ids
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let db = self.db()?;
        let mut stmt = db.prepare(
            "SELECT id,title,snippet(memory,3,'','',' … ',32)
             FROM memory WHERE project=?1 AND memory MATCH ?2
             AND (?3 IS NULL OR id IN (SELECT value FROM json_each(?3)))
             ORDER BY bm25(memory,0.0,0.0,4.0,1.0),id LIMIT 128",
        )?;
        let matches = stmt.query_map(
            params![
                project,
                words.into_iter().collect::<Vec<_>>().join(" OR "),
                scope
            ],
            |r| {
                Ok(Hit {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    text: r.get(2)?,
                })
            },
        )?;
        let mut out = vec![];
        let mut left = budget.min(65536);
        let mut seen = BTreeSet::new();
        for hit in matches {
            let h = hit?;
            let n = h.title.len() + h.text.len();
            if n <= left && (!deduplicate || seen.insert(digest(&h.text))) {
                left -= n;
                out.push(h);
            }
            if out.len() == 30 {
                break;
            }
        }
        Ok(out)
    }
    /// Node restrictions survive a backup restore even though the restored
    /// profile must reacquire its execution and account grants.
    pub fn model_licenses(&self) -> Result<ModelLicenses> {
        Ok(self.local("allowed-model-licenses/v1")?.unwrap_or_default())
    }

    pub fn set_model_licenses(&self, policy: &ModelLicenses) -> Result<()> {
        self.set_local("allowed-model-licenses/v1", policy)
    }

    /// Read an existing, stopped profile's policy for a standalone benchmark
    /// or model transfer without running migrations or changing the database.
    pub fn read_model_licenses(path: &Path, who: &Identity) -> Result<ModelLicenses> {
        use rusqlite::OpenFlags;
        let db = Connection::open_with_flags(
            backup::sql_path(path),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        backup::unlock(&db, who)?;
        let data: Option<Vec<u8>> = db
            .query_row(
                "SELECT data FROM local WHERE id=?1",
                ["allowed-model-licenses/v1"],
                |row| row.get(0),
            )
            .optional()?;
        Ok(data.map(load).transpose()?.unwrap_or_default())
    }

    pub fn local<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let db = self.db()?;
        Self::local_in(&db, key)
    }
    fn local_in<T: DeserializeOwned>(db: &Connection, key: &str) -> Result<Option<T>> {
        db.query_row("SELECT data FROM local WHERE id=?1", [key], |r| r.get(0))
            .optional()?
            .map(load)
            .transpose()
    }
    pub fn set_local<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.db()?.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
            params![key, bytes(value)?],
        )?;
        Ok(())
    }
    /// Commit an owner decision against both the last local state and the
    /// exact project revision under review. No shared event is created.
    /// Keep the guard free of calls back into this store.
    pub fn set_local_if<T: Default + DeserializeOwned + Eq + Serialize, R>(
        &self,
        key: &str,
        previous: &T,
        next: &T,
        project: &str,
        guard: impl FnOnce(&Charter, &View) -> Result<R>,
    ) -> Result<R> {
        self.replace_local(key, previous, next, |tx| {
            guard(&read_charter(tx, project)?, &read_view(tx, project)?)
        })
    }
    /// Keep local-only updates, including withdrawals after losing project
    /// access, from overwriting a concurrent decision.
    pub fn compare_set_local<T: Default + DeserializeOwned + Eq + Serialize>(
        &self,
        key: &str,
        previous: &T,
        next: &T,
    ) -> Result<()> {
        self.replace_local(key, previous, next, |_| Ok(()))
    }
    fn replace_local<T: Default + DeserializeOwned + Eq + Serialize, R>(
        &self,
        key: &str,
        previous: &T,
        next: &T,
        guard: impl FnOnce(&Connection) -> Result<R>,
    ) -> Result<R> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let current: T = Self::local_in(&tx, key)?.unwrap_or_default();
        ensure!(
            &current == previous,
            "local decisions changed. Reopen this profile and review the current state"
        );
        let reviewed = guard(&tx)?;
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
            params![key, bytes(next)?],
        )?;
        tx.commit()?;
        Ok(reviewed)
    }
    /// Atomically store related local state, such as a model and its trial
    /// allowance or a consumed maintenance attempt and its reason.
    /// No replicated event is created.
    pub fn set_local_batch(&self, entries: &[(&str, serde_json::Value)]) -> Result<()> {
        self.write_local_batch(entries, |_| Ok(()))
    }
    /// Apply multiple local changes only against a synchronized project.
    /// The guard runs inside the transaction and must not call this store.
    pub fn set_local_batch_if(
        &self,
        entries: &[(&str, serde_json::Value)],
        project: &str,
        guard: impl FnOnce(&Charter, &View) -> Result<()>,
    ) -> Result<()> {
        self.write_local_batch(entries, |tx| {
            let pending: i64 =
                tx.query_row("SELECT pending FROM projects WHERE id=?1", [project], |r| {
                    r.get(0)
                })?;
            ensure!(
                pending == 0,
                "Wait for project synchronization before setup."
            );
            guard(&read_charter(tx, project)?, &read_view(tx, project)?)
        })
    }
    fn write_local_batch(
        &self,
        entries: &[(&str, serde_json::Value)],
        guard: impl FnOnce(&Connection) -> Result<()>,
    ) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        guard(&tx)?;
        for (key, value) in entries {
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
                params![key, bytes(value)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn remove_local(&self, key: &str) -> Result<()> {
        self.db()?.execute("DELETE FROM local WHERE id=?1", [key])?;
        Ok(())
    }
    /// Consume precisely the one-use decision observed by this dispatcher.
    /// A replacement by a different revision must remain untouched.
    pub fn consume_local(&self, key: &str, expected: &serde_json::Value) -> Result<bool> {
        Ok(self.db()?.execute(
            "DELETE FROM local WHERE id=?1 AND data=?2",
            params![key, bytes(expected)?],
        )? == 1)
    }
    /// Update the hardware record and invalidate hardware-specific decisions
    /// together. A crash must never leave a new host with previous authority.
    pub fn record_hardware_change(
        &self,
        key: &str,
        state: &impl Serialize,
        replacement: bool,
    ) -> Result<()> {
        ensure!(key == "machine/profile/v1", "invalid hardware state key");
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let archive = format!("before-hardware-change/{}/", kithrail_core::id());
        tx.execute("INSERT INTO local(id,data) SELECT ?1 || id,data FROM local WHERE id LIKE 'benchmark/%' OR id='idle-benchmarks/v1'", [&archive])?;
        tx.execute(
            "DELETE FROM local WHERE id LIKE 'benchmark/%' OR id='idle-benchmarks/v1'",
            [],
        )?;
        if replacement {
            tx.execute("DELETE FROM local WHERE id='private-workforce/v1'", [])?;
            tx.execute("DELETE FROM local WHERE id LIKE 'provider-login/%'", [])?;
            tx.execute(
                "INSERT INTO local(id,data) SELECT ?1 || id,data FROM local WHERE id='settings'",
                [&archive],
            )?;
            tx.execute("DELETE FROM local WHERE id='settings' OR id LIKE 'account-authorization/%' OR id LIKE 'limits/%' OR id LIKE 'intake/%' OR id='model-trials/grants/v1' OR id='model-trials/staging/v1' OR id='private-rewards/session/v1' OR id LIKE 'private-study/live/%' OR id LIKE 'private-study/preview/%'",[])?;
            tx.execute(
                "DELETE FROM local WHERE id IN ('private-supervision/grants/v1','private-farm/public-enabled/v1','private-farm/public-outbox/v1')",
                [],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
            params![key, bytes(state)?],
        )?;
        tx.commit()?;
        Ok(())
    }
    /// Only run on a private, staged recovery copy before it is made live.
    /// Keep commitments and outstanding reservations, but never treat a
    /// historical spending limit, checkout path or signing grant as current.
    pub fn prepare_restore(&self) -> Result<()> {
        backup::check_pages(&*self.db()?)?;
        for p in self.projects()? {
            self.rebuild(&p)?;
        }
        let mut db = self.db()?;
        let tx = db.transaction()?;
        tx.execute("INSERT OR REPLACE INTO local(id,data) SELECT 'restored-settings',data FROM local WHERE id='settings'",[])?;
        tx.execute("DELETE FROM local WHERE id='settings' OR id LIKE 'account-authorization/%' OR id LIKE 'limits/%' OR id LIKE 'intake/%' OR id='model-trials/grants/v1' OR id='model-trials/staging/v1' OR id LIKE 'private-study/live/%' OR id LIKE 'private-study/preview/%'",[])?;
        tx.execute(
            "DELETE FROM local WHERE id IN ('private-supervision/grants/v1','private-farm/public-enabled/v1','private-farm/public-outbox/v1')",
            [],
        )?;
        tx.execute("DELETE FROM local WHERE id=?1", [backup::UPGRADE_KEY])?;
        // A restored snapshot may predate spending a scheduler opportunity.
        // Start the local counters afresh instead of reusing that allowance.
        tx.execute("DELETE FROM local WHERE id LIKE 'exploration/v1/%'", [])?;
        // A backup can recover evidence, never a live wallet authorization
        // or a replayable challenge. Pair this installation explicitly.
        tx.execute(
            "DELETE FROM local WHERE id IN ('private-rewards/session/v1','private-workforce/v1')",
            [],
        )?;
        tx.execute("DELETE FROM package_refs", [])?;
        tx.execute("DELETE FROM packages", [])?;
        tx.execute(
            "DELETE FROM local WHERE id LIKE 'cargo-layer/%' OR id LIKE 'review-checkpoint/%'",
            [],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES('restored-at',?1)",
            [bytes(&now())?],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod service_recovery {
    use super::*;

    #[test]
    fn opening_an_existing_store_never_initializes_a_missing_or_empty_profile() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("organization.sqlite");
        let who = Identity::generate();
        assert!(Store::open_existing(&path, who.clone()).is_err());
        assert!(!path.exists());
        fs::File::create(&path)?;
        assert!(Store::open_existing(&path, who.clone()).is_err());
        assert_eq!(path.metadata()?.len(), 0);
        let store = Store::open(&path, who.clone())?;
        store.db()?.pragma_update(None, "user_version", 0)?;
        drop(store);
        assert!(Store::open_existing(&path, who).is_err());
        Ok(())
    }

    #[test]
    fn supervised_upgrade_keeps_one_rollback_copy_and_saved_peer_mode() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("organization.sqlite");
        let who = Identity::generate();
        let store = Store::open(&path, who.clone())?;
        let key = "network/desktop-start/v1";
        store.set_local(key, &"offline")?;
        store
            .db()?
            .pragma_update(None, "user_version", SCHEMA - 1)?;
        drop(store);

        assert!(Store::open_existing(&path, Identity::generate()).is_err());
        let store = Store::open_existing(&path, who.clone())?;
        let saved = store.upgrade_backup()?.expect("rollback copy");
        assert_eq!(saved.previous_schema, SCHEMA - 1);
        drop(store);
        let again = Store::open_existing(&path, who)?;
        assert_eq!(again.local::<String>(key)?.as_deref(), Some("offline"));
        assert_eq!(again.upgrade_backup()?.unwrap().name, saved.name);
        Ok(())
    }
}
