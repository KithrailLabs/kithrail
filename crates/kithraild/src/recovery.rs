//! Offline verification and restore. The incoming archive and original key
//! stay untouched. Only a fully verified, disabled node can be installed.
use super::*;

pub(super) fn label(dir: &Path) -> String {
    blake3::hash(dir.as_os_str().as_encoded_bytes())
        .to_hex()
        .to_string()
}

pub(super) fn check(
    dir: &Path,
    backup: &Path,
    who: Identity,
    install: bool,
    enroll: bool,
) -> Result<Value> {
    let destination = dir.join("organization.sqlite");
    if install {
        for name in [
            "organization.sqlite",
            "organization.sqlite-wal",
            "organization.sqlite-shm",
            "organization.sqlite-journal",
        ] {
            let path = dir.join(name);
            ensure!(
                !path.try_exists()? && !path.is_symlink(),
                "restore requires an empty installation"
            );
        }
    }
    #[cfg(windows)]
    let source = kithrail_windows::read_private(backup)?;
    #[cfg(unix)]
    let source = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(backup)?;
    let meta = source.metadata()?;
    let len = meta.len();
    ensure!(
        meta.is_file() && len >= 4096 && len % 512 == 0,
        "expected a complete encrypted backup file"
    );
    if destination.is_file() {
        #[cfg(windows)]
        ensure!(
            !same_file::is_same_file(backup, &destination)?,
            "select an exported backup instead of the running database"
        );
        #[cfg(unix)]
        let current = destination.metadata()?;
        #[cfg(unix)]
        ensure!(
            meta.dev() != current.dev() || meta.ino() != current.ino(),
            "select an exported backup instead of the running database"
        );
    }
    let stage = tempfile::tempdir_in(dir)?;
    let path = stage.path().join("verified.sqlite");
    let copied = kithrail_store::save_private(&path, source.take(len))?;
    ensure!(copied == len, "backup changed during verification");
    let db = Store::open_backup(&path, who)?;
    db.prepare_restore()?;
    // A backup cannot authorize the desktop to start a new peer listener.
    db.remove_local(crate::desktop_network::KEY)?;
    let projects = db.projects()?;
    let info = json!({"projects":projects,"device":db.identity().id(),"execution":"disabled",
        "requires_enrollment":true,"verified":true,"installed":install,"bytes":len});
    if install {
        if enroll {
            db.identity().enroll_recovered(&label(dir))?;
        }
        db.backup(&destination)?;
    }
    Ok(info)
}
