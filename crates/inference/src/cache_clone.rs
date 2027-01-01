//! Optional macOS staging for large, locally supplied model files.
use super::cache_install::Lease;
use anyhow::{Result, ensure};
use rustix::fs::{FileType, Mode, OFlags, flistxattr, fstat, open, openat};
use std::{
    fs::{File, Permissions},
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::fs::PermissionsExt,
    },
    path::Path,
};
use tempfile::NamedTempFile;

fn eligible(file: BorrowedFd<'_>, flags: u32) -> bool {
    // A clone carries file flags and extended attributes. Never strip them
    // from either file. An unknown or oversized list requires a byte copy.
    let mut names = [0u8; 128];
    flags == 0
        && flistxattr(file, &mut names[..])
            .is_ok_and(|n| n == 0 || &names[..n] == b"com.apple.provenance\0")
}

/// Run on a blocking worker. Only the caller's original descriptor identifies
/// the input. A failed optimization leaves that descriptor at its prior offset.
pub(super) fn create(
    source: BorrowedFd<'_>,
    cache: &Path,
    bytes: u64,
) -> Result<Option<(NamedTempFile, Lease)>> {
    let original = fstat(source)?;
    ensure!(
        FileType::from_raw_mode(original.st_mode) == FileType::RegularFile
            && u64::try_from(original.st_size) == Ok(bytes),
        "wrong weight size or invalid file"
    );
    // CLONE_NOOWNERCOPY makes the caller the new owner. An ACL or
    // membership that let us open the original may not exist on the clone.
    if original.st_mode & 0o400 == 0 || !eligible(source, original.st_flags) {
        return Ok(None);
    }
    let Ok(mut dir) = Lease::create(cache) else {
        return Ok(None);
    };
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let Ok(parent) = open(dir.path(), flags | OFlags::DIRECTORY, Mode::empty()) else {
        return Ok(None);
    };
    let private = fstat(&parent)?;
    if private.st_mode & 0o7777 != 0o700 || private.st_dev != original.st_dev {
        return Ok(None);
    }
    // sys/clonefile.h. Never request CLONE_ACL from the source.
    const CLONE_NOOWNERCOPY: u32 = 0x0002;
    let name = c"weights.gguf";
    // SAFETY: Both descriptors remain open for the syscall. The static
    // NUL-terminated filename is a single component inside a new directory.
    let status = unsafe {
        libc::fclonefileat(
            source.as_raw_fd(),
            parent.as_raw_fd(),
            name.as_ptr(),
            CLONE_NOOWNERCOPY,
        )
    };
    if status != 0 {
        return Ok(None);
    }
    let Ok(fd) = openat(&parent, name, flags, Mode::empty()) else {
        // Reading the original can depend on an ACL that was not copied.
        return Ok(None);
    };
    let copy = File::from(fd);
    let staged = fstat(&copy)?;
    ensure!(
        FileType::from_raw_mode(staged.st_mode) == FileType::RegularFile
            && staged.st_dev == original.st_dev
            && staged.st_ino != original.st_ino
            && staged.st_nlink == 1
            && staged.st_uid == private.st_uid
            && staged.st_size == original.st_size,
        "invalid staged model clone"
    );
    copy.set_permissions(Permissions::from_mode(0o600))?;
    ensure!(
        fstat(&copy)?.st_mode & 0o7777 == 0o600,
        "invalid model clone permissions"
    );
    let temp = dir.register(copy)?;
    // Record the clone before any optional fallback so a generated
    // attribute cannot leave an unaccounted staging file behind.
    if !eligible(temp.as_file().as_fd(), staged.st_flags) {
        return Ok(None);
    }
    // Reopen verifies the stage pathname still denotes the same file.
    temp.reopen()?.sync_all()?;
    Ok(Some((temp, dir)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Model, catalog};
    use rustix::fs::{XattrFlags, fsetxattr, fstatfs};
    use sha2::{Digest, Sha256};
    use std::{fs, io::Seek, os::unix::fs::MetadataExt};
    use tokio_util::sync::CancellationToken;

    const WEIGHTS: &[u8] = b"GGUFtest weights";

    fn model() -> Result<Model> {
        let mut model = catalog()?.remove(0);
        model.bytes = WEIGHTS.len() as u64;
        model.sha256 = hex::encode(Sha256::digest(WEIGHTS));
        Ok(model)
    }

    fn apfs(file: &File) -> Result<bool> {
        let name = fstatfs(file)?.f_fstypename.map(|b| b as u8);
        Ok(name.starts_with(b"apfs\0"))
    }

    #[tokio::test]
    async fn private_clone_uses_open_descriptor_and_checks_the_final_bytes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        let retained = root.path().join("original");
        let cache = root.path().join("cache");
        let dest = cache.join("verified.gguf");
        fs::create_dir(&cache)?;
        fs::write(&source, WEIGHTS)?;
        fs::set_permissions(&source, Permissions::from_mode(0o444))?;
        let file = File::open(&source)?;
        fs::rename(&source, &retained)?;
        fs::write(&source, b"wrong path")?;
        let model = model()?;
        assert!(create(file.as_fd(), &cache, model.bytes + 1).is_err());
        let Some((copy, dir)) = create(file.as_fd(), &cache, model.bytes)? else {
            assert!(!apfs(&file)?, "expected an APFS clone on a private volume");
            assert_eq!(fs::read_dir(&cache)?.count(), 0);
            return Ok(());
        };
        assert_eq!(fs::metadata(dir.path())?.mode() & 0o7777, 0o700);
        assert_eq!(file.metadata()?.mode() & 0o7777, 0o444);
        let meta = copy.as_file().metadata()?;
        assert!(meta.is_file() && meta.nlink() == 1);
        assert_ne!(meta.ino(), file.metadata()?.ino());
        assert_eq!(meta.mode() & 0o7777, 0o600);
        assert_eq!(fs::read(copy.path())?, WEIGHTS);
        fs::write(copy.path(), b"GGUFtest corrupt")?;
        assert_eq!(fs::read(&retained)?, WEIGHTS);
        let token = CancellationToken::new();
        let error = model
            .publish_import(copy, dir, &dest, &token)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("integrity"));
        assert_eq!(fs::read_dir(&cache)?.count(), 0);
        let (copy, dir) = create(file.as_fd(), &cache, model.bytes)?.unwrap();
        fs::remove_file(retained)?;
        model.publish_import(copy, dir, &dest, &token).await?;
        assert_eq!(fs::read(&dest)?, WEIGHTS);
        assert_eq!(fs::read_dir(&cache)?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn metadata_exclusions_leave_the_source_ready_for_byte_copy() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source");
        let cache = root.path().join("cache");
        let dest = cache.join("fallback.gguf");
        fs::create_dir(&cache)?;
        fs::write(&source, WEIGHTS)?;
        let writable = File::options().write(true).open(&source)?;
        let added = fsetxattr(
            &writable,
            "org.kithrail.test",
            b"marker",
            XattrFlags::empty(),
        );
        drop(writable);
        let mut file = File::open(&source)?;
        assert!(!eligible(file.as_fd(), 1));
        let model = model()?;
        let xattrs = added.is_ok();
        if xattrs || apfs(&file)? {
            added?;
            assert!(!eligible(file.as_fd(), 0));
            assert!(create(file.as_fd(), &cache, model.bytes)?.is_none());
        } else {
            // Exercise an unavailable staging directory on non-xattr volumes.
            assert!(create(file.as_fd(), &source, model.bytes)?.is_none());
        }
        assert_eq!(file.stream_position()?, 0);
        assert_eq!(fs::read_dir(&cache)?.count(), 0);
        let mut progress = Vec::new();
        model
            .copy_to_cache(
                tokio::fs::File::from_std(file),
                &dest,
                &CancellationToken::new(),
                |n| progress.push(n),
            )
            .await?;
        assert_eq!(progress, [model.bytes]);
        assert_eq!(fs::read(&dest)?, WEIGHTS);
        assert_eq!(fs::read(&source)?, WEIGHTS);
        if xattrs {
            assert!(!eligible(File::open(&source)?.as_fd(), 0));
            assert!(eligible(File::open(&dest)?.as_fd(), 0));
        }
        Ok(())
    }

    #[test]
    fn source_without_owner_read_access_skips_cloning_before_staging() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("original");
        let cache = root.path().join("cache");
        fs::create_dir(&cache)?;
        fs::write(&source, WEIGHTS)?;
        let input = File::open(&source)?;
        fs::set_permissions(&source, Permissions::from_mode(0o040))?;
        assert!(create(input.as_fd(), &cache, WEIGHTS.len() as u64)?.is_none());
        assert_eq!(fs::read_dir(&cache)?.count(), 0);
        assert_eq!(input.metadata()?.mode() & 0o777, 0o040);
        Ok(())
    }
}
