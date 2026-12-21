//! Read-only synthetic snapshot served entirely inside the VM. The guest
//! kernel copies changed files to the private ext4 disk via OverlayFS. Only
//! the approved manifest has names. Fetches address fixed-size blocks by slot.
use super::{Arc, Mutex, Wire};
use anyhow::{Context, Result, ensure};
use fuser::{
    Config, Errno, FileAttr, FileHandle, FileType, Filesystem, Generation, INodeNo, LockOwner,
    MountOption, OpenFlags, ReplyAttr, ReplyData, ReplyDirectory, ReplyEntry, ReplyXattr, Session,
    SessionACL,
};
use kithrail_protocol::{
    Reply, Request, SOURCE_BATCH, SOURCE_BLOCK, SOURCE_FILES, SourceFile, unb64,
};
use std::{
    collections::BTreeMap,
    ffi::{CString, OsStr},
    fs::OpenOptions,
    os::fd::AsRawFd,
    sync::{OnceLock, RwLock},
    time::{Duration, UNIX_EPOCH},
};

const TTL: Duration = Duration::from_secs(3600);
const ROOT: INodeNo = INodeNo(1);

struct Node {
    parent: INodeNo,
    children: BTreeMap<String, INodeNo>,
    file: Option<u32>,
    attr: FileAttr,
}
impl Node {
    fn new(ino: INodeNo, parent: INodeNo, source: Option<(u32, &SourceFile)>) -> Self {
        let (size, executable) = source.map_or((4096, true), |(_, f)| (f.size, f.executable));
        let attr = FileAttr {
            ino,
            size,
            blocks: size.div_ceil(512),
            atime: UNIX_EPOCH,
            mtime: UNIX_EPOCH,
            ctime: UNIX_EPOCH,
            crtime: UNIX_EPOCH,
            uid: 1000,
            gid: 1000,
            flags: 0,
            rdev: 0,
            blksize: 4096,
            kind: if source.is_some() {
                FileType::RegularFile
            } else {
                FileType::Directory
            },
            perm: if executable { 0o755 } else { 0o644 },
            nlink: if source.is_some() { 1 } else { 2 },
        };
        Self {
            parent,
            children: BTreeMap::new(),
            file: source.map(|s| s.0),
            attr,
        }
    }
}
struct Index {
    entries: Vec<Node>,
    count: u32,
    sealed: bool,
}
impl Index {
    fn get(&self, id: INodeNo) -> Option<&Node> {
        self.entries
            .get(usize::try_from(id.0).ok()?.checked_sub(1)?)
    }
    fn insert(&mut self, input: &SourceFile) -> Result<()> {
        let path = &input.path;
        ensure!(
            path.len() <= 1024
                && !path.starts_with('.')
                && !path
                    .chars()
                    .any(|c| c.is_control() || c == ':' || c == '\\'),
            "bad source path"
        );
        let mut parts = path.split('/').peekable();
        let mut parent = ROOT;
        while let Some(part) = parts.next() {
            ensure!(
                part.len() <= 255
                    && !matches!(part, "" | "." | "..")
                    && !part.eq_ignore_ascii_case(".git"),
                "bad source component"
            );
            let last = parts.peek().is_none();
            let pos = parent.0 as usize - 1;
            if let Some(child) = self.entries[pos].children.get(part).copied() {
                ensure!(
                    !last && self.get(child).unwrap().file.is_none(),
                    "ambiguous source path"
                );
                parent = child;
                continue;
            }
            ensure!(
                self.entries.len() < SOURCE_FILES * 2,
                "too many source paths"
            );
            let id = INodeNo(self.entries.len() as u64 + 1);
            let node = Node::new(id, parent, last.then_some((self.count, input)));
            self.entries.push(node);
            self.entries[pos].children.insert(part.into(), id);
            if !last {
                self.entries[pos].attr.nlink += 1;
            }
            parent = id;
        }
        self.count += 1;
        Ok(())
    }
}

struct Block {
    file: u32,
    offset: u64,
    data: Vec<u8>,
}
pub(super) struct Layer {
    index: RwLock<Index>,
    wire: OnceLock<Arc<Mutex<Wire>>>,
    cache: Mutex<Option<Block>>,
}
struct Server(Arc<Layer>);

fn mount(source: &str, point: &str, kind: &str, flags: libc::c_ulong, options: &str) -> Result<()> {
    let s = CString::new(source)?;
    let p = CString::new(point)?;
    let t = CString::new(kind)?;
    let o = CString::new(options)?;
    // SAFETY: all strings are local, nul terminated and live for this call.
    // All mount parameters are fixed by the guest image and the device FD.
    if unsafe { libc::mount(s.as_ptr(), p.as_ptr(), t.as_ptr(), flags, o.as_ptr().cast()) } != 0 {
        return Err(std::io::Error::last_os_error()).context("mount private source view");
    }
    Ok(())
}
impl Layer {
    pub(super) fn mount() -> Result<Arc<Self>> {
        let layer = Arc::new(Self {
            wire: OnceLock::new(),
            cache: Mutex::new(None),
            index: RwLock::new(Index {
                entries: vec![Node::new(ROOT, ROOT, None)],
                count: 0,
                sealed: false,
            }),
        });
        let fd = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/fuse")?;
        let options = format!(
            "fd={},rootmode=40000,user_id=1000,group_id=1000,default_permissions,allow_other",
            fd.as_raw_fd()
        );
        let flags = libc::MS_NODEV | libc::MS_NOSUID;
        mount(
            "kithrail-inputs",
            "/run/private/inputs",
            "fuse",
            flags | libc::MS_RDONLY,
            &options,
        )?;
        let mut config = Config::default();
        config.acl = SessionACL::All;
        config.mount_options = vec![MountOption::RO, MountOption::DefaultPermissions];
        let server = Session::from_fd(Server(layer.clone()), fd.into(), SessionACL::All, config)?;
        std::thread::Builder::new()
            .name("source-layer".into())
            .spawn(move || {
                if let Err(e) = server.run() {
                    eprintln!("source layer unavailable: {e}");
                }
            })?;
        mount(
            "overlay",
            "/work",
            "overlay",
            flags,
            "lowerdir=/run/private/inputs,upperdir=/run/private/drive/upper,workdir=/run/private/drive/overlay,index=off",
        )?;
        Ok(layer)
    }
    pub(super) fn connect(&self, wire: Arc<Mutex<Wire>>) -> Result<()> {
        ensure!(
            self.wire.set(wire).is_ok(),
            "source layer already connected"
        );
        Ok(())
    }
    pub(super) fn append(&self, start: u32, files: Vec<SourceFile>, last: bool) -> Result<Reply> {
        let mut index = self.index.write().unwrap();
        ensure!(
            !index.sealed
                && start == index.count
                && !files.is_empty()
                && files.len() <= SOURCE_BATCH
                && start as usize + files.len() <= SOURCE_FILES,
            "invalid source manifest sequence"
        );
        for f in files {
            index.insert(&f)?;
        }
        index.sealed = last;
        Ok(Reply::Ok)
    }
    fn fetch(&self, file: u32, offset: u64, total: u64) -> Result<Block> {
        ensure!(
            unsafe { libc::geteuid() } == 1000,
            "file requests require a restricted worker"
        );
        let mut conn = self
            .wire
            .get()
            .context("no source connection")?
            .lock()
            .unwrap();
        conn.respond(&Reply::Fetch { file, offset })?;
        let Request::SourceBlock { data } = conn.receive()? else {
            anyhow::bail!("missing source block")
        };
        let data = unb64(&data)?;
        ensure!(
            data.len() as u64 == (total - offset).min(SOURCE_BLOCK as u64),
            "short source block"
        );
        Ok(Block { file, offset, data })
    }
    fn read(&self, file: u32, total: u64, mut pos: u64, size: u32) -> Result<Vec<u8>> {
        ensure!(size <= 1024 * 1024, "oversized read");
        let end = pos.saturating_add(size as u64).min(total);
        let mut bytes = Vec::with_capacity(end.saturating_sub(pos) as usize);
        let mut current = self.cache.lock().unwrap();
        while pos < end {
            let offset = pos - pos % (SOURCE_BLOCK as u64);
            if current
                .as_ref()
                .is_none_or(|b| b.file != file || b.offset != offset)
            {
                *current = Some(self.fetch(file, offset, total)?);
            }
            let data = &current.as_ref().unwrap().data;
            let start = (pos - offset) as usize;
            let stop = data.len().min((end - offset) as usize);
            bytes.extend_from_slice(&data[start..stop]);
            pos += (stop - start) as u64;
        }
        Ok(bytes)
    }
}

impl Filesystem for Server {
    fn lookup(&self, _: &fuser::Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let index = self.0.index.read().unwrap();
        let entry = name
            .to_str()
            .and_then(|key| index.get(parent)?.children.get(key))
            .and_then(|id| index.get(*id));
        if let Some(entry) = entry.filter(|_| index.sealed) {
            reply.entry(&TTL, &entry.attr, Generation(1));
        } else {
            reply.error(Errno::ENOENT)
        }
    }
    fn getattr(&self, _: &fuser::Request, ino: INodeNo, _: Option<FileHandle>, reply: ReplyAttr) {
        let index = self.0.index.read().unwrap();
        if let Some(entry) = index.get(ino) {
            reply.attr(&TTL, &entry.attr)
        } else {
            reply.error(Errno::ENOENT)
        }
    }
    fn readdir(
        &self,
        _: &fuser::Request,
        ino: INodeNo,
        _: FileHandle,
        offset: u64,
        mut reply: ReplyDirectory,
    ) {
        let index = self.0.index.read().unwrap();
        let Some(dir) = index.get(ino).filter(|n| n.file.is_none()) else {
            return reply.error(Errno::ENOTDIR);
        };
        let mut listing = [(".", ino), ("..", dir.parent)]
            .into_iter()
            .chain(
                dir.children
                    .iter()
                    .filter(|_| index.sealed)
                    .map(|(name, id)| (name.as_str(), *id)),
            )
            .enumerate()
            .skip(offset as usize);
        for (i, (name, id)) in &mut listing {
            if reply.add(id, i as u64 + 1, index.get(id).unwrap().attr.kind, name) {
                break;
            }
        }
        reply.ok();
    }
    fn read(
        &self,
        _: &fuser::Request,
        ino: INodeNo,
        _: FileHandle,
        offset: u64,
        size: u32,
        _: OpenFlags,
        _: Option<LockOwner>,
        reply: ReplyData,
    ) {
        let target = {
            let index = self.0.index.read().unwrap();
            index
                .get(ino)
                .filter(|_| index.sealed)
                .and_then(|n| Some((n.file?, n.attr.size)))
        };
        let Some((file, total)) = target else {
            return reply.error(Errno::ENOENT);
        };
        match self.0.read(file, total, offset, size) {
            Ok(bytes) => reply.data(&bytes),
            Err(_) => reply.error(Errno::EIO),
        }
    }
    fn getxattr(&self, _: &fuser::Request, _: INodeNo, _: &OsStr, _: u32, reply: ReplyXattr) {
        reply.error(Errno::ENODATA)
    }
    fn listxattr(&self, _: &fuser::Request, _: INodeNo, size: u32, reply: ReplyXattr) {
        if size == 0 {
            reply.size(0)
        } else {
            reply.data(&[])
        }
    }
}
