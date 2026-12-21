//! Encrypted snapshots. Use SQLite's transaction-aware backup API to include
//! committed WAL pages without ever opening another raw descriptor on the live
//! file. The destination has its own salt and the same device key.
use super::*;
use rusqlite::{
    OpenFlags,
    backup::{Backup, StepResult},
};

pub(super) const UPGRADE_KEY: &str = "upgrade-backup/v4";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpgradeBackup {
    pub name: String,
    pub bytes: u64,
    pub created: u64,
    pub previous_schema: i64,
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub(super) fn unlock(db: &Connection, who: &Identity) -> Result<()> {
    let raw = Zeroizing::new(format!("x'{}'", hex::encode(who.database().as_slice())));
    db.pragma_update(None, "key", raw.as_str())?;
    let cipher: String = db
        .pragma_query_value(None, "cipher_version", |r| r.get(0))
        .context("SQLCipher required")?;
    ensure!(!cipher.is_empty(), "SQLCipher unavailable");
    Ok(())
}

pub(super) fn check_pages(db: &Connection) -> Result<()> {
    let mut check = db.prepare("PRAGMA cipher_integrity_check")?;
    ensure!(
        check.column_count() > 0 && check.query([])?.next()?.is_none(),
        "encrypted page integrity failure"
    );
    let result: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(result == "ok", "damaged backup");
    ensure!(
        db.prepare("PRAGMA foreign_key_check")?
            .query([])?
            .next()?
            .is_none(),
        "incomplete backup"
    );
    Ok(())
}

fn snapshot(db: &Connection, who: &Identity, dest: &Path) -> Result<u64> {
    ensure!(
        !dest.try_exists()? && !dest.is_symlink(),
        "backup already exists"
    );
    let parent = parent(dest);
    let private = tempfile::Builder::new()
        .prefix(".kithrail-backup-")
        .tempdir_in(parent)?;
    let file = super::private_temp(private.path())?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    {
        let mut out = Connection::open_with_flags(file.path(), flags)?;
        unlock(&out, who)?;
        out.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        // The caller holds the store mutex. Busy and locked are failures,
        // never an indefinite retry while a new daemon waits to start.
        let status = Backup::new(db, &mut out)?.step(-1)?;
        ensure!(status == StepResult::Done, "database is busy");
        out.close().map_err(|(_, e)| e)?;
    }
    // Validate a closed, independently reopened file before it gets a name.
    {
        let copy = Connection::open_with_flags(file.path(), flags)?;
        unlock(&copy, who)?;
        copy.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")?;
        let schema: i64 = copy.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(schema == version, "backup schema changed");
        // sqlite3_backup can copy the source WAL flag. Convert only the
        // newly created snapshot to a stand-alone, rollback-journal file.
        let mode: String = copy.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
        ensure!(mode == "delete", "backup requires sidecar files");
        check_pages(&copy)?;
        copy.close().map_err(|(_, e)| e)?;
    }
    let bytes = file.as_file().metadata()?.len();
    ensure!(bytes >= 4096, "empty backup");
    file.as_file().sync_all()?;
    file.persist_noclobber(dest).map_err(|e| e.error)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(bytes)
}

pub(super) fn before_upgrade(
    db: &Connection,
    path: &Path,
    who: &Identity,
    previous_schema: i64,
) -> Result<UpgradeBackup> {
    let name = format!("before-v4-{}.kithrail-db", id());
    let dest = parent(path).join(&name);
    let bytes=snapshot(db,who,&dest).context("could not save the encrypted pre-upgrade backup. Check profile space and permissions. The old schema is unchanged")?;
    Ok(UpgradeBackup {
        name,
        bytes,
        created: now(),
        previous_schema,
    })
}

impl Store {
    pub fn upgrade_backup(&self) -> Result<Option<UpgradeBackup>> {
        let Some(info) = self.local::<UpgradeBackup>(UPGRADE_KEY)? else {
            return Ok(None);
        };
        let name = Path::new(&info.name);
        ensure!(
            name.file_name() == Some(name.as_os_str())
                && info.name.starts_with("before-v4-")
                && info.name.ends_with(".kithrail-db"),
            "invalid upgrade backup name"
        );
        Ok(fs::symlink_metadata(parent(&self.path).join(name))
            .ok()
            .filter(|meta| meta.is_file() && meta.len() == info.bytes)
            .map(|_| info))
    }

    pub fn backup(&self, dest: &Path) -> Result<()> {
        snapshot(&*self.db()?, &self.who, dest)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn encrypted_pre_upgrade_file_opens_as_the_old_schema_exactly_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("organization.sqlite");
        let who = Identity::generate();
        let first = Store::open(&path, who.clone())?;
        assert!(first.upgrade_backup()?.is_none());
        let project = first.create(ProjectSpec::observe("Before the bridge", "Connect towns"))?;
        let before = first.view(&project)?;
        first.db()?.execute_batch("DROP TABLE IF EXISTS migration_fixture; CREATE TABLE migration_fixture(id INTEGER); PRAGMA user_version=3;")?;
        drop(first);
        let count = || {
            fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .filter(|f| f.file_name().to_string_lossy().starts_with("before-v4-"))
                .count()
        };
        assert!(Store::open(&path, Identity::generate()).is_err());
        assert_eq!(count(), 0);
        let upgraded = Store::open(&path, who.clone())?;
        assert_eq!(count(), 1);
        let info = upgraded.upgrade_backup()?.unwrap();
        assert_eq!(info.previous_schema, 3);
        let old = dir.path().join(&info.name);
        assert_eq!(old.metadata()?.permissions().mode() & 0o777, 0o600);
        assert_eq!(old.metadata()?.len(), info.bytes);
        let prior = fs::read(&old)?;
        assert!(!prior.windows(17).any(|w| w == b"Before the bridge"));
        assert_ne!(&prior[..16], &fs::read(&path)?[..16]);
        let verify = Connection::open_with_flags(&old, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        unlock(&verify, &who)?;
        assert_eq!(
            verify.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            3
        );
        assert_eq!(digest(&read_view(&verify, &project)?), digest(&before));
        drop(verify);
        drop(upgraded);
        let current = Store::open(&path, who.clone())?;
        assert_eq!(count(), 1);
        assert_eq!(current.upgrade_backup()?.unwrap().name, info.name);
        let restored = dir.path().join("verify-private-copy");
        fs::copy(&old, &restored)?;
        let restored = Store::open_backup(&restored, who.clone())?;
        restored.prepare_restore()?;
        assert!(restored.upgrade_backup()?.is_none());
        assert_eq!(digest(&restored.view(&project)?), digest(&before));
        assert_eq!(count(), 1);
        assert_eq!(fs::read(&old)?, prior);
        fs::rename(&old, dir.path().join("moved"))?;
        assert!(current.upgrade_backup()?.is_none());
        Ok(())
    }

    #[test]
    fn an_online_snapshot_includes_committed_wal_records_and_refuses_collisions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("main");
        let who = Identity::generate();
        let live = Store::open(&path, who.clone())?;
        live.db()?.execute_batch("PRAGMA wal_autocheckpoint=0;")?;
        live.set_local("note", &"at backup time")?;
        assert!(dir.path().join("main-wal").metadata()?.len() > 0);
        let target = dir.path().join("copy");
        live.backup(&target)?;
        let sealed = fs::read(&target)?;
        live.set_local("note", &"later")?;
        assert!(live.backup(&target).is_err());
        let other = dir.path().join("symlink");
        symlink(dir.path().join("absent"), &other)?;
        assert!(live.backup(&other).is_err());
        assert_eq!(sealed, fs::read(&target)?);
        let restored = Store::open_backup(&target, who)?;
        assert_eq!(
            restored.local::<String>("note")?.as_deref(),
            Some("at backup time")
        );
        assert_eq!(live.local::<String>("note")?.as_deref(), Some("later"));
        Ok(())
    }
}
