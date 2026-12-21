//! Local integrity checks for explicitly protected validation inputs.
//! Register after populating the pinned tree and before repository code runs.
//! A change invalidates the rest of this guest, even if a later check would
//! otherwise pass. This is a diagnostic within the VM, not host isolation.
use anyhow::{Result, ensure};
use kithrail_protocol::{Reply, SOURCE_FILES};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[derive(PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    mode: u32,
    hash: blake3::Hash,
}

fn stamp(path: &Path) -> Result<Stamp> {
    const MAX: u64 = 128 * 1024 * 1024;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= MAX,
        "invalid protected input"
    );
    let mut hash = blake3::Hasher::new();
    let read = std::io::copy(&mut file.take(metadata.len() + 1), &mut hash)?;
    ensure!(read == metadata.len(), "protected file changed size");
    Ok(Stamp {
        device: metadata.dev(),
        inode: metadata.ino(),
        mode: metadata.mode(),
        hash: hash.finalize(),
    })
}

#[derive(Default)]
pub(crate) struct Guard {
    files: BTreeMap<String, Stamp>,
    #[cfg(target_os = "linux")]
    notices: Option<notices::Notices>,
    problem: Option<String>,
}

impl Guard {
    pub(crate) fn add(
        &mut self,
        paths: Vec<String>,
        resolve: impl Fn(&str) -> Result<std::path::PathBuf>,
    ) -> Result<Reply> {
        ensure!(
            !paths.is_empty()
                && paths.len() <= 128
                && self.files.len() + paths.len() <= SOURCE_FILES,
            "invalid protected input set"
        );
        #[cfg(target_os = "linux")]
        if self.notices.is_none() {
            self.notices = Some(notices::Notices::open()?);
        }
        for name in paths {
            let path = resolve(&name)?;
            ensure!(!self.files.contains_key(&name), "duplicate protected file");
            #[cfg(target_os = "linux")]
            if let Some(n) = &mut self.notices {
                n.watch(&path, &name)?;
            }
            self.files.insert(name, stamp(&path)?);
        }
        Ok(Reply::Ok)
    }

    fn check(&self, resolve: impl Fn(&str) -> Result<std::path::PathBuf>) -> Result<()> {
        for (name, expected) in &self.files {
            ensure!(
                resolve(name)
                    .and_then(|p| stamp(&p))
                    .is_ok_and(|s| &s == expected),
                "protected input changed or disappeared: {name}"
            );
        }
        #[cfg(target_os = "linux")]
        if let Some(n) = &self.notices {
            n.verify()?;
        }
        Ok(())
    }

    pub(crate) fn run(
        &mut self,
        visual: bool,
        resolve: impl Fn(&str) -> Result<std::path::PathBuf>,
        action: impl FnOnce() -> Result<Reply>,
    ) -> Result<Reply> {
        if self.problem.is_none() {
            let result = self.check(&resolve).and_then(|()| {
                let answer = action();
                self.check(&resolve)?;
                Ok(answer)
            });
            match result {
                Ok(reply) => return reply,
                Err(problem) => {
                    self.problem = Some(format!("Kithrail blocked validation. {problem}"))
                }
            }
        }
        let stderr = self.problem.clone().unwrap();
        if visual {
            Ok(Reply::Visual {
                stdout: String::new(),
                stderr,
                truncated: false,
                screenshot: None,
            })
        } else {
            Ok(Reply::Check {
                code: 125,
                stdout: String::new(),
                stderr,
                truncated: false,
            })
        }
    }
}

// Content comparisons cover a persistent change. Linux also notifies us of
// writes followed by a restore between the two comparisons. A lost watch,
// queue overflow or other unexpected notice invalidates the check too.
#[cfg(target_os = "linux")]
mod notices {
    use super::*;
    use std::{
        ffi::CString,
        io::{Error, ErrorKind},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::ffi::OsStrExt,
        },
    };
    pub(super) struct Notices {
        file: fs::File,
        paths: BTreeMap<i32, String>,
    }
    impl Notices {
        pub(super) fn open() -> Result<Self> {
            // SAFETY: no pointers. The descriptor is owned exclusively by the
            // controller and is closed on exec before starting any tool.
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            if fd < 0 {
                return Err(Error::last_os_error().into());
            }
            // SAFETY: fd is valid and not yet owned by a File.
            let file = unsafe { fs::File::from_raw_fd(fd) };
            Ok(Self {
                file,
                paths: BTreeMap::new(),
            })
        }
        pub(super) fn watch(&mut self, path: &Path, name: &str) -> Result<()> {
            let mask = libc::IN_MODIFY
                | libc::IN_ATTRIB
                | libc::IN_DELETE_SELF
                | libc::IN_MOVE_SELF
                | libc::IN_DONT_FOLLOW;
            let path = CString::new(path.as_os_str().as_bytes())?;
            // SAFETY: path is NUL-terminated for the lifetime of this call.
            let wd = unsafe { libc::inotify_add_watch(self.file.as_raw_fd(), path.as_ptr(), mask) };
            if wd < 0 {
                anyhow::bail!(
                    "cannot watch protected input {name}: {}",
                    Error::last_os_error()
                );
            }
            self.paths.insert(wd, name.to_owned());
            Ok(())
        }
        pub(super) fn verify(&self) -> Result<()> {
            let mut buf = [0; 4096];
            loop {
                match (&self.file).read(&mut buf) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e.into()),
                    Ok(n) => {
                        ensure!(
                            n >= std::mem::size_of::<libc::inotify_event>(),
                            "protected input monitoring interrupted"
                        );
                        // The Linux ABI puts the native-endian signed watch
                        // descriptor first. Any notification is blocking.
                        let id = i32::from_ne_bytes(buf[..4].try_into().unwrap());
                        if let Some(path) = self.paths.get(&id) {
                            anyhow::bail!("protected input modified during validation: {path}");
                        }
                        anyhow::bail!("lost protected input monitoring");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_outside_and_inside_validation_are_distinguished() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let open = |name: &str| Ok(temp.path().join(name));
        let path = open("check")?;
        fs::write(&path, "test")?;
        let mut guard = Guard::default();
        guard.add(vec!["check".to_owned()], open)?;
        let result = guard.run(false, open, || {
            fs::write(open("output")?, "okay")?;
            Ok(Reply::Ok)
        })?;
        assert!(matches!(result, Reply::Ok));
        let result = guard.run(false, open, || {
            fs::write(&path, "skip")?;
            Ok(Reply::Check {
                code: 0,
                stdout: "passed".into(),
                stderr: String::new(),
                truncated: false,
            })
        })?;
        assert!(
            matches!(result,Reply::Check{code:125,stderr,stdout,..} if stderr.contains("check") && stdout.is_empty())
        );
        fs::write(&path, "test")?;
        assert!(matches!(
            guard.run(true, open, || panic!("no retry in the same guest"))?,
            Reply::Visual {
                screenshot: None,
                ..
            }
        ));
        Ok(())
    }

    #[test]
    fn missing_replaced_or_linked_input_blocks_before_execution() -> Result<()> {
        for replacement in ["missing", "same", "link"] {
            let tmp = tempfile::tempdir()?;
            let path = tmp.path().join("test");
            fs::write(&path, "good")?;
            let mut g = Guard::default();
            let open = |_: &str| Ok(path.clone());
            g.add(vec!["test".into()], open)?;
            let backup = tmp.path().join("backup");
            fs::rename(&path, &backup)?;
            match replacement {
                "same" => fs::write(&path, "good")?,
                "link" => std::os::unix::fs::symlink(&backup, &path)?,
                _ => {}
            }
            assert!(matches!(
                g.run(false, open, || panic!("input replaced"))?,
                Reply::Check { code: 125, .. }
            ));
        }
        Ok(())
    }
}
