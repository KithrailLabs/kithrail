use super::*;
use kithrail_identity::{decrypt, encrypt};

pub const MAX_OBJECT: usize = 128 * 1024 * 1024;
fn object_context(project: &str, id: &str, epoch: u64) -> String {
    format!("kithrail/object/v1/{project}/{epoch}/{id}")
}

/// Preserve objects between storage of a packet and its first signed reference.
#[must_use]
pub struct ArtifactLease(Arc<AtomicUsize>);
impl Drop for ArtifactLease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) fn used(conn: &Connection) -> Result<u64> {
    Ok(conn
        .query_row("SELECT used FROM object_usage WHERE singleton=1", [], |r| {
            r.get::<_, i64>(0)
        })?
        .try_into()?)
}

// Leave space for SQLite pages, WAL checkpointing and cancellation cleanup.
// Quota accounting is separate. Check only the next packet here.
fn packet_headroom(available_bytes: u64, reserve_mib: u64) -> u64 {
    const MIB: u64 = 1 << 20;
    (available_bytes.saturating_sub(reserve_mib.saturating_mul(MIB)) / 3).saturating_sub(MIB)
}
impl Store {
    pub fn preserve(&self) -> ArtifactLease {
        self.writing.fetch_add(1, Ordering::AcqRel);
        self.leases_started.fetch_add(1, Ordering::AcqRel);
        ArtifactLease(self.writing.clone())
    }
    pub fn set_cache_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Release);
    }
    /// This reserve applies to the encrypted database's volume, which can
    /// differ from the temporary guest volume. Recheck under the write lock
    /// so concurrent transfers cannot rely on stale availability.
    pub fn set_disk_floor(&self, mib: u32) {
        self.disk_floor.store(u64::from(mib), Ordering::Release);
    }
    pub fn cache_disk_allowance(&self) -> Result<u64> {
        let reserve = self.disk_floor.load(Ordering::Acquire);
        #[cfg(unix)]
        let available = {
            let stat = rustix::fs::statvfs(self.path.as_path())?;
            stat.f_bavail.saturating_mul(stat.f_frsize)
        };
        #[cfg(windows)]
        let available = kithrail_windows::available_bytes(
            self.path.parent().context("missing profile directory")?,
        )?;
        Ok(packet_headroom(available, reserve))
    }
    pub(super) fn check_disk(&self, bytes: usize) -> Result<()> {
        ensure!(
            bytes as u64 <= self.cache_disk_allowance()?,
            "insufficient disk space for the encrypted cache. Free space on the profile volume"
        );
        Ok(())
    }
    pub fn cache_usage(&self) -> Result<u64> {
        let db = self.db()?;
        used(&db)
    }
    pub fn cache_remaining(&self) -> Result<u64> {
        Ok(self
            .limit
            .load(Ordering::Acquire)
            .saturating_sub(self.cache_usage()?)
            .min(self.cache_disk_allowance()?))
    }
    fn insert_packet(&self, project: &str, id: &str, packet: &[u8]) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        self.insert_packet_tx(&tx, project, id, packet)?;
        tx.commit()?;
        Ok(())
    }
    pub(super) fn insert_packet_tx(
        &self,
        tx: &Connection,
        project: &str,
        id: &str,
        packet: &[u8],
    ) -> Result<()> {
        self.write_packet_tx(tx, project, id, packet, None)
    }
    fn write_packet_tx(
        &self,
        tx: &Connection,
        project: &str,
        id: &str,
        packet: &[u8],
        stage: Option<&str>,
    ) -> Result<()> {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM objects WHERE project=?1 AND id=?2)",
            params![project, id],
            |r| r.get(0),
        )?;
        if exists {
            let pending: Option<String> = tx.query_row(
                "SELECT (SELECT batch FROM snapshot_staging WHERE project=?1 AND id=?2)",
                params![project, id],
                |r| r.get(0),
            )?;
            ensure!(
                pending.is_none() || pending.as_deref() == stage,
                "object belongs to an unfinished snapshot"
            );
        } else {
            ensure!(
                used(tx)?.saturating_add(packet.len() as u64) <= self.limit.load(Ordering::Acquire),
                "encrypted artifact cache is full"
            );
            self.check_disk(packet.len())?;
            tx.execute(
                "INSERT INTO objects(project,id,packet) VALUES (?1,?2,?3)",
                params![project, id, packet],
            )?;
            if let Some(batch) = stage {
                tx.execute(
                    "INSERT INTO snapshot_staging(project,id,batch) VALUES (?1,?2,?3)",
                    params![project, id, batch],
                )?;
            }
        }
        Ok(())
    }
    pub(super) fn seal_packet(&self, ch: &Charter, data: &[u8]) -> Result<(Id, Vec<u8>)> {
        let project = &ch.current().project;
        ensure!(data.len() <= MAX_OBJECT, "object exceeds chunk size");
        let p = ch.current();
        p.grant(&self.who.id(), now())?;
        let id = blake3::hash(data).to_hex().to_string();
        let keys = ch.keys(&self.who)?;
        let mut packet = p.epoch.to_be_bytes().to_vec();
        packet.extend(encrypt(
            &keys[p.epoch as usize - 1],
            &object_context(project, &id, p.epoch),
            data,
        )?);
        Ok((id, packet))
    }
    pub fn put(&self, project: &str, data: &[u8]) -> Result<Id> {
        let (id, packet) = self.seal_packet(&self.charter(project)?, data)?;
        self.insert_packet(project, &id, &packet)?;
        Ok(id)
    }
    /// Include the authenticated envelope in transfer budgets. SQLite's BLOB
    /// length query can skip reading the payload for oversized objects.
    pub fn advertised_objects(&self, project: &str) -> Result<Vec<(Id, u64)>> {
        Ok(self.inventory_view(project)?.1)
    }
    /// Read delivery state and the encrypted object inventory under the same lock.
    pub fn inventory_view(&self, project: &str) -> Result<(View, Vec<(Id, u64)>)> {
        let db = self.db()?;
        let view = read_view(&db, project)?;
        let live = Self::live(&view);
        let mut q = db.prepare_cached(
            "SELECT id,length(packet) FROM available_objects WHERE project=?1 ORDER BY id",
        )?;
        let rows = q.query_map([project], |r| Ok((r.get::<_, Id>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (key, size) = row?;
            if live.contains(&key) {
                out.push((key, u64::try_from(size)?));
            }
        }
        Ok((view, out))
    }
    pub fn object_ids(&self, project: &str) -> Result<Vec<Id>> {
        let db = self.db()?;
        let mut q = db.prepare("SELECT id FROM available_objects WHERE project=?1 ORDER BY id")?;
        Ok(q.query_map([project], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn packet(&self, project: &str, id: &str) -> Result<Vec<u8>> {
        Ok(self.db()?.query_row(
            "SELECT packet FROM available_objects WHERE project=?1 AND id=?2",
            params![project, id],
            |r| r.get(0),
        )?)
    }
    fn unseal(&self, project: &str, id: &str, packet: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            valid_hash(id) && (48..=MAX_OBJECT + 48).contains(&packet.len()),
            "invalid object packet"
        );
        let epoch = u64::from_be_bytes(packet[..8].try_into()?);
        let ch = self.charter(project)?;
        ch.current().grant(&self.who.id(), now())?;
        let keys = ch.keys(&self.who)?;
        let key = keys
            .get((epoch as usize).wrapping_sub(1))
            .context("object has unknown key")?;
        let bytes = decrypt(key, &object_context(project, id, epoch), &packet[8..])?;
        ensure!(
            blake3::hash(&bytes).to_hex().as_str() == id,
            "artifact integrity failure"
        );
        Ok(bytes)
    }
    pub fn accept_packet(&self, project: &str, id: &str, packet: &[u8]) -> Result<()> {
        self.unseal(project, id, packet)?;
        self.insert_packet(project, id, packet)
    }
    /// A small structured report must never cause a peer to allocate a
    /// large unrelated artifact just because a note references its hash.
    pub fn small_object(&self, project: &str, id: &str, limit: u32) -> Result<Vec<u8>> {
        let packet:Vec<u8>=self.db()?.query_row(
            "SELECT packet FROM available_objects WHERE project=?1 AND id=?2 AND length(packet)<=?3",
            params![project,id,i64::from(limit)+48], |row|row.get(0))?;
        self.unseal(project, id, &packet)
    }
    pub fn get(&self, project: &str, id: &str) -> Result<Vec<u8>> {
        self.unseal(project, id, &self.packet(project, id)?)
    }
    pub fn references(&self, project: &str) -> Result<BTreeSet<Id>> {
        Ok(Self::live(&self.view(project)?))
    }
    pub fn live(v: &View) -> BTreeSet<Id> {
        let mut ids = BTreeSet::new();
        ids.extend(v.trials.keys().cloned());
        ids.extend(
            v.reproductions
                .values()
                .flat_map(|r| r.findings.iter().map(|f| f.observation.proof.clone())),
        );
        if let Some(s) = &v.snapshot {
            ids.insert(s.manifest.clone());
            ids.extend(s.chunks.iter().cloned());
        }
        for note in v.knowledge.values() {
            ids.extend(note.evidence.iter().filter(|k| valid_hash(k)).cloned());
        }
        for a in v.attempts.values().chain(v.claim_drafts.values()) {
            if let Some(k) = &a.artifact {
                ids.insert(k.clone());
            }
        }
        for c in v.candidates.values() {
            ids.insert(c.artifact.clone());
            ids.extend(
                c.checks
                    .iter()
                    .chain(c.reviews.values().flat_map(|r| &r.reruns))
                    .map(|k| k.proof.clone()),
            );
        }
        ids
    }
    pub fn collect_unreferenced(&self, project: &str, keep: &BTreeSet<Id>) -> Result<usize> {
        self.collect_with_private_refs(project, || Ok(keep.clone()))
    }
    /// Resolve device-private references outside the database lock. A lease
    /// may start, save more references and end before the transaction begins.
    /// In that case leave collection for the next pass. These objects never
    /// become signed references or enter the advertised project inventory.
    pub fn collect_with_private_refs(
        &self,
        project: &str,
        private: impl FnOnce() -> Result<BTreeSet<Id>>,
    ) -> Result<usize> {
        let started = self.leases_started.load(Ordering::Acquire);
        if self.writing.load(Ordering::Acquire) != 0 {
            return Ok(0);
        }
        let keep = private()?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if self.writing.load(Ordering::Acquire) != 0
            || self.leases_started.load(Ordering::Acquire) != started
        {
            return Ok(0);
        }
        let mut live = Self::live(&read_view(&tx, project)?);
        live.extend(keep);
        let dead = {
            let mut q = tx.prepare("SELECT id FROM available_objects WHERE project=?1")?;
            q.query_map([project], |row| row.get::<_, Id>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|k| !live.contains(k))
                .collect::<Vec<_>>()
        };
        for k in &dead {
            tx.execute(
                "DELETE FROM objects WHERE project=?1 AND id=?2",
                params![project, k],
            )?;
        }
        tx.commit()?;
        Ok(dead.len())
    }
}

/// New ciphertext is kept outside all object lookups until a signed snapshot
/// commits. Existing content can be shared by multiple snapshots. Dropping an
/// unfinished writer removes only new packets from its own batch.
pub struct SnapshotWriter<'a> {
    store: &'a Store,
    project: Id,
    policy: Id,
    batch: Id,
    ids: BTreeSet<Id>,
    _lease: ArtifactLease,
    finished: bool,
}

impl Store {
    pub fn stage_snapshot(&self, project: &str, policy: &str) -> Result<SnapshotWriter<'_>> {
        let ch = self.charter(project)?;
        let p = ch.current();
        let node = self.who.id();
        ensure!(
            ch.head() == policy && (node == p.publisher || node == p.owner),
            "snapshot authority changed"
        );
        p.grant(&node, now())?;
        Ok(SnapshotWriter {
            store: self,
            project: project.into(),
            policy: policy.into(),
            batch: kithrail_core::id(),
            ids: Default::default(),
            _lease: self.preserve(),
            finished: false,
        })
    }

    pub(super) fn discard_staged(&self, batch: Option<&str>) -> Result<()> {
        // Bound WAL growth while reclaiming a large interrupted snapshot.
        // Each delete cascades to its staging marker and decrements usage.
        loop {
            let removed = self.db()?.execute(
                "DELETE FROM objects WHERE (project,id) IN (
                    SELECT project,id FROM snapshot_staging WHERE ?1 IS NULL OR batch=?1 LIMIT 1
                 )",
                [batch],
            )?;
            if removed == 0 {
                return Ok(());
            }
        }
    }
}

impl SnapshotWriter<'_> {
    pub fn put(&mut self, data: &[u8]) -> Result<Id> {
        ensure!(!self.finished, "snapshot already finished");
        let ch = self.store.charter(&self.project)?;
        ensure!(
            ch.head() == self.policy,
            "project access changed. Inspect the recipients again"
        );
        let (id, packet) = self.store.seal_packet(&ch, data)?;
        if !self.ids.contains(&id) {
            ensure!(self.ids.len() < 8193, "snapshot exceeds chunk limit");
            let mut db = self.store.db()?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            self.store
                .write_packet_tx(&tx, &self.project, &id, &packet, Some(&self.batch))?;
            tx.commit()?;
            self.ids.insert(id.clone());
        }
        Ok(id)
    }

    /// Confirm membership and pin the manifest in the same transaction as
    /// the release of all its chunks. No bulk data is recopied at this step.
    pub fn commit(&mut self, snapshot: Snapshot) -> Result<()> {
        ensure!(!self.finished, "snapshot already finished");
        let mut ids = snapshot.chunks.clone();
        ids.insert(snapshot.manifest.clone());
        ensure!(self.ids == ids, "snapshot inventory changed");
        let mut db = self.store.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let charter = read_charter(&tx, &self.project)?;
        let at = now();
        ensure!(
            charter.head() == self.policy
                && charter.current().grants.values().all(|g| g.active(at)),
            "project access changed. Inspect the recipients again"
        );
        self.store
            .append_tx(&tx, &self.project, Action::Snapshot { snapshot })?;
        tx.execute("DELETE FROM snapshot_staging WHERE batch=?1", [&self.batch])?;
        tx.commit()?;
        self.finished = true;
        Ok(())
    }
}

impl Drop for SnapshotWriter<'_> {
    fn drop(&mut self) {
        if !self.finished {
            // A crash or I/O failure leaves the batch private. Opening the
            // profile again retries the same cleanup before serving requests.
            let _ = self.store.discard_staged(Some(&self.batch));
        }
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn disk_reserve_blocks_new_packets_but_keeps_existing_data_readable() -> Result<()> {
        const MIB: u64 = 1048576;
        assert_eq!(packet_headroom(0, 100), 0);
        assert_eq!(packet_headroom(127 * MIB, 100), 8 * MIB);
        let tmp = tempfile::tempdir()?;
        let db = Store::open(tmp.path().join("db"), Identity::generate())?;
        let project = db.create(ProjectSpec::observe("Storage", "Retry after low disk"))?;
        let id = db.put(&project, b"saved")?;
        let other = db.seal_packet(&db.charter(&project)?, b"later")?;
        let used = db.cache_usage()?;
        db.set_disk_floor(u32::MAX);
        assert_eq!(db.cache_remaining()?, 0);
        assert_eq!(db.get(&project, &id)?, b"saved");
        assert_eq!(db.put(&project, b"saved")?, id);
        assert!(db.accept_packet(&project, &other.0, &other.1).is_err());
        assert!(db.put(&project, b"not saved").is_err());
        assert_eq!(db.cache_usage()?, used);
        db.set_disk_floor(0);
        db.accept_packet(&project, &other.0, &other.1)?;
        assert_eq!(db.get(&project, &other.0)?, b"later");
        Ok(())
    }
    #[test]
    fn unfinished_ciphertext_stays_private_and_recovery_reclaims_only_its_quota() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = Identity::generate();
        let db = Store::open(tmp.path().join("source"), key.clone())?;
        let spec = ProjectSpec::observe("Inventory", "Keep the old selection until replacement");
        let p = db.create(spec.clone())?;
        let policy = db.charter(&p)?.head();
        let original = db.put(&p, b"keep")?;
        let usage = db.cache_usage()?;
        let backup = tmp.path().join("backup");
        {
            db.set_cache_limit(usage + 51);
            let mut writer = db.stage_snapshot(&p, &policy)?;
            assert_eq!(writer.put(b"keep")?, original);
            let added = writer.put(b"new")?;
            assert_eq!(writer.put(b"new")?, added);
            assert_eq!(db.cache_remaining()?, 0);
            assert!(writer.put(b"too much").is_err());
            assert!(db.get(&p, &added).is_err());
            assert!(db.packet(&p, &added).is_err());
            assert!(db.put(&p, b"new").is_err());
            assert_eq!(db.object_ids(&p)?, std::slice::from_ref(&original));
            assert!(db.advertised_objects(&p)?.is_empty());
            assert_eq!(db.get(&p, &original)?, b"keep");
            assert!(db.view(&p)?.snapshot.is_none());
            let mut competing = db.stage_snapshot(&p, &policy)?;
            assert!(competing.put(b"new").is_err());
            db.backup(&backup)?;
        }
        assert_eq!(db.cache_usage()?, usage);
        let recovered = Store::open_backup(&backup, key)?;
        assert_eq!(recovered.cache_usage()?, usage);
        assert!(recovered.view(&p)?.snapshot.is_none());
        assert_eq!(recovered.get(&p, &original)?, b"keep");
        db.set_cache_limit(4096);
        let mut writer = db.stage_snapshot(&p, &policy)?;
        let a = writer.put(b"new")?;
        let manifest = writer.put(b"index")?;
        let mut snapshot = Snapshot {
            spec: digest(&spec),
            chunks: Default::default(),
            bytes: 3,
            manifest,
        };
        assert!(writer.commit(snapshot.clone()).is_err());
        assert!(db.get(&p, &a).is_err());
        snapshot.chunks.insert(a.clone());
        writer.commit(snapshot.clone())?;
        assert_eq!(db.advertised_objects(&p)?.len(), 2);
        assert_eq!(db.view(&p)?.snapshot, Some(snapshot.clone()));
        assert!(writer.commit(snapshot).is_err());
        assert_eq!(db.get(&p, &a)?, b"new");
        assert_eq!(db.get(&p, &original)?, b"keep");
        Ok(())
    }
}
