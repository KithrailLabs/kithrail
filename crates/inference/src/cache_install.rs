//! A local model can take several GiB to copy. The daemon and CLI share a
//! cache, so process age and filename alone cannot identify abandoned work.
use anyhow::{Context, Result, ensure};
use kithrail_core::{digest, id, valid_hash};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Seek, Write},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempPath};

const PREFIX: &str = ".kithrail-install-";
const LOCK: &str = "lease";
const PART: &str = "weights.gguf";

#[cfg(unix)]
fn owner() -> u32 {
    // SAFETY: geteuid takes no arguments and always succeeds.
    unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn new_file(path: &Path) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    Ok(File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?)
}

#[cfg(windows)]
fn new_file(path: &Path) -> Result<File> {
    Ok(kithrail_windows::create_file(path)?)
}

#[cfg(unix)]
fn open_file(path: &Path) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    Ok(File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?)
}

#[cfg(windows)]
fn open_file(path: &Path) -> Result<File> {
    Ok(kithrail_windows::read_private(path)?)
}

// File length and modification time change during transfer. Neither is a
// stable identifier. Never accept a second link, including a published file.
#[cfg(unix)]
fn identity(file: &File) -> Result<String> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    ensure!(
        m.is_file() && m.nlink() == 1 && m.mode() & 0o7777 == 0o600 && m.uid() == owner(),
        "expected a private staging file"
    );
    let created = m
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    Ok(digest(&(m.dev(), m.ino(), created)))
}

#[cfg(windows)]
fn identity(file: &File) -> Result<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    kithrail_windows::check_file(file, false)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file stays open and the output is one writable structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(digest(&(
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftCreationTime.dwHighDateTime,
        info.ftCreationTime.dwLowDateTime,
    )))
}

fn header(dir: &Path, lease: &File) -> Result<String> {
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .context("missing stage name")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = dir.symlink_metadata()?;
        ensure!(
            m.is_dir() && m.mode() & 0o7777 == 0o700 && m.uid() == owner(),
            "invalid model staging directory"
        );
    }
    #[cfg(windows)]
    kithrail_windows::check_private(dir, true)?;
    Ok(format!(
        "kithrail:install:v1\n{name}\n{}\n",
        identity(lease)?
    ))
}

/// One private directory per transfer. Hold the lock until publication or
/// cancellation, including while a detached blocking worker still owns it.
pub(super) struct Lease {
    dir: PathBuf,
    lock: File,
}

impl Lease {
    pub(super) fn create(cache: &Path) -> Result<Self> {
        let dir = cache.join(format!("{PREFIX}{}", id()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&dir)?;
        }
        #[cfg(windows)]
        kithrail_windows::create_dir(&dir)?;
        let mut lock = new_file(&dir.join(LOCK))?;
        lock.try_lock()?;
        let tag = header(&dir, &lock)?;
        lock.write_all(tag.as_bytes())?;
        Ok(Self { dir, lock })
    }

    #[cfg(target_os = "macos")]
    pub(super) fn path(&self) -> &Path {
        &self.dir
    }

    pub(super) fn ordinary(cache: &Path) -> Result<(NamedTempFile, Self)> {
        let mut lease = Self::create(cache)?;
        let file = new_file(&lease.dir.join(PART))?;
        let temp = lease.register(file)?;
        Ok((temp, lease))
    }

    pub(super) fn register(&mut self, file: File) -> Result<NamedTempFile> {
        let mut path = TempPath::try_from_path(self.dir.join(PART))?;
        let key = identity(&file)?;
        self.lock.write_all(key.as_bytes())?;
        self.lock.sync_all()?;
        // Only the lease may remove an unpublished file. Blind unlink on
        // drop would also remove an unrelated replacement at the same path.
        path.disable_cleanup(true);
        let temp = NamedTempFile::from_parts(file, path);
        temp.reopen()?;
        Ok(temp)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = cleanup(&self.dir, &mut self.lock);
    }
}

fn cleanup(dir: &Path, lock: &mut File) -> Result<()> {
    let tag = header(dir, lock)?;
    let journal = dir.join(LOCK);
    ensure!(
        identity(&open_file(&journal)?)? == identity(lock)?,
        "staging lease changed"
    );
    lock.rewind()?;
    let mut record = String::new();
    lock.take(256).read_to_string(&mut record)?;
    let expected = record
        .strip_prefix(&tag)
        .context("invalid model staging journal")?;
    ensure!(
        expected.is_empty() || valid_hash(expected),
        "incomplete staging record"
    );
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        ensure!(
            matches!(entry.file_name().to_str(), Some(LOCK | PART)) && entry.file_type()?.is_file(),
            "unexpected staging entry"
        );
    }
    let part = dir.join(PART);
    match part.symlink_metadata() {
        Ok(m) => {
            ensure!(
                m.is_file() && identity(&open_file(&part)?)? == expected,
                "staged file changed"
            );
            fs::remove_file(part)?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    fs::remove_file(journal)?;
    fs::remove_dir(dir)?;
    Ok(())
}

/// Reclaim only explicitly journaled local imports and catalog downloads.
/// Signed trial directories and unmarked legacy temporary files are separate.
pub fn recover_model_installs(cache: &Path) -> Result<usize> {
    match cache.symlink_metadata() {
        Ok(m) => ensure!(m.is_dir(), "invalid model cache"),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e.into()),
    }
    let mut count = 0;
    for entry in fs::read_dir(cache)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix(PREFIX)) else {
            continue;
        };
        if id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || !entry.file_type()?.is_dir()
        {
            continue;
        }
        let dir = entry.path();
        if let Ok(mut lock) = open_file(&dir.join(LOCK))
            && lock.try_lock().is_ok()
            && cleanup(&dir, &mut lock).is_ok()
        {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests;
