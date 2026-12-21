//! Keep only the worker's private, verified APFS clone eligible for paging.
//! A cache update must never truncate a live memory mapping.
use super::*;
use std::{
    ffi::CString,
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
};

pub(super) fn create(source: &Path, dir: &tempfile::TempDir) -> Result<Option<PathBuf>> {
    let directory = dir.path().canonicalize()?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
    let path = directory.join("weights.gguf");
    let original = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(path.as_os_str().as_bytes())?;
    // sys/clonefile.h. Do not inherit the original owner's identity or ACLs.
    const CLONE_NOFOLLOW: u32 = 1;
    const CLONE_NOOWNERCOPY: u32 = 2;
    // SAFETY: Both NUL-terminated paths are live for the call. The destination
    // does not yet exist and is inside this process's new private directory.
    let rc = unsafe {
        libc::clonefile(
            original.as_ptr(),
            target.as_ptr(),
            CLONE_NOFOLLOW | CLONE_NOOWNERCOPY,
        )
    };
    if rc != 0 {
        // Different volumes and filesystems without clones use the ordinary
        // copying reader. Never allocate a second multi-GiB file as a fallback.
        return Ok(None);
    }
    let metadata = fs::symlink_metadata(&path)?;
    ensure!(
        metadata.is_file() && metadata.nlink() == 1,
        "invalid model snapshot"
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400))?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_is_private_independent_and_ephemeral() -> Result<()> {
        let store = tempfile::tempdir()?;
        let source = store.path().join("source");
        fs::write(&source, b"original weights")?;
        let empty = tempfile::tempdir_in(&store)?;
        let Some(copy) = create(&source, &empty)? else {
            // The fallback is expected on a non-APFS test volume.
            ensure!(fs::read_dir(&empty)?.next().is_none());
            return Ok(());
        };
        let metadata = fs::metadata(&copy)?;
        assert_ne!(metadata.ino(), fs::metadata(&source)?.ino());
        assert_eq!(metadata.mode() & 0o777, 0o400);
        assert_eq!(fs::metadata(&empty)?.mode() & 0o777, 0o700);
        fs::write(&source, b"changed")?;
        fs::remove_file(&source)?;
        assert_eq!(fs::read(&copy)?, b"original weights");
        drop(empty);
        assert!(!copy.exists());
        Ok(())
    }
}
