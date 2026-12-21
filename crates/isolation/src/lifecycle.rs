use super::*;
use std::{
    fs::{self, File},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};
const MARKER: &[u8] = b"kithrail:disposable-guest:v1\n";
pub(crate) fn guard(dir: &Path) -> Result<File> {
    let mut guard = fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(dir.join("lease"))?;
    guard.lock()?;
    guard.write_all(MARKER)?;
    guard.sync_all()?;
    Ok(guard)
}
/// Serialize preallocation across all launches using this node's scratch
/// directory. A sparse disk would make the next capacity check overoptimistic.
#[cfg(target_os = "macos")]
pub(crate) fn reserve(disk: &Path, scratch: &Path, limits: &Limits) -> Result<()> {
    use std::os::fd::AsRawFd;
    let lock = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(scratch)?;
    lock.lock()?;
    let keep = u64::from(limits.min_free_mib);
    let size = i64::from(limits.disk_mib) * 1048576;
    ensure!(
        free_mib(scratch)? >= u64::from(limits.disk_mib) + keep,
        "insufficient free disk"
    );
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(disk)?;
    let mut storage = libc::fstore_t {
        fst_flags: libc::F_ALLOCATEALL,
        fst_posmode: libc::F_PEOFPOSMODE,
        fst_offset: 0,
        fst_length: size,
        fst_bytesalloc: 0,
    };
    // SAFETY: the owned descriptor and the initialized fstore_t are valid
    // for this synchronous F_PREALLOCATE operation.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_PREALLOCATE, &mut storage) } != 0 {
        return Err(std::io::Error::last_os_error()).context("unable to reserve guest storage");
    }
    ensure!(
        storage.fst_bytesalloc >= size,
        "host did not allocate a complete disk"
    );
    file.set_len(size as u64)?;
    ensure!(
        free_mib(scratch)? >= keep,
        "insufficient storage after disk reservation"
    );
    Ok(())
}

/// Only remove abandoned volumes with our marker, the right owner, an available
/// exclusive lock, and exactly the expected files. Never follow symlinks.
pub fn recover(scratch: &Path) -> Result<usize> {
    ensure!(
        scratch.is_absolute() && !scratch.is_symlink(),
        "invalid scratch root"
    );
    let mut count = 0;
    for entry in fs::read_dir(scratch)? {
        let entry = entry?;
        let dir = entry.path();
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with("kithrail-vm-")
            || !entry.file_type()?.is_dir()
            || entry.metadata()?.uid() != unsafe { libc::geteuid() }
        {
            continue;
        }
        let path = dir.join("lease");
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == MARKER.len() as u64)
        {
            continue;
        }
        let Ok(mut lease) = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
        else {
            continue;
        };
        if lease.try_lock().is_err() {
            continue;
        }
        let mut bytes = [0; MARKER.len()];
        if lease.read_exact(&mut bytes).is_err() || bytes != MARKER {
            continue;
        }
        if fs::read_dir(&dir)?.any(|f| {
            f.is_err()
                || !f.is_ok_and(|f| {
                    matches!(f.file_name().to_str(), Some("lease" | "writable.raw"))
                        && f.file_type().is_ok_and(|t| t.is_file())
                })
        }) {
            continue;
        }
        let disk = dir.join("writable.raw");
        if disk.is_file() {
            fs::remove_file(disk)?
        }
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        count += 1;
    }
    Ok(count)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    fn disk_reservation_honors_the_host_floor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("disk");
        let mut limits = Limits {
            disk_mib: 64,
            min_free_mib: u32::MAX,
            ..Default::default()
        };
        assert!(reserve(&file, dir.path(), &limits).is_err() && !file.exists());
        limits.min_free_mib = 128;
        reserve(&file, dir.path(), &limits)?;
        assert_eq!(file.metadata()?.len(), 64 << 20);
        assert!(file.metadata()?.blocks() * 512 >= 64 << 20);
        assert!(reserve(&file, dir.path(), &limits).is_err());
        Ok(())
    }
    #[test]
    fn startup_only_reclaims_marked_orphans() -> Result<()> {
        let root = tempfile::tempdir()?;
        let job = root.path().join("kithrail-vm-abandoned");
        let other = root.path().join("kithrail-vm-unrelated");
        fs::create_dir(&job)?;
        fs::create_dir(&other)?;
        let lock = guard(&job)?;
        fs::write(job.join("writable.raw"), "disk")?;
        assert_eq!(recover(root.path())?, 0);
        drop(lock);
        assert_eq!(recover(root.path())?, 1);
        assert!(other.exists() && !job.exists());
        Ok(())
    }
}
