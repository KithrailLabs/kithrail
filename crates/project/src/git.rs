use super::*;
use sha1::{Digest, Sha1};
use std::borrow::Cow;
use std::{process::Stdio, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
};

pub fn git_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}
pub fn blob_hash(data: &[u8]) -> String {
    git_object("blob", data)
}
pub(crate) fn git_object(kind: &str, data: &[u8]) -> String {
    let mut sha = Sha1::new();
    sha.update(format!("{kind} {}\0", data.len()).as_bytes());
    sha.update(data);
    hex::encode(sha.finalize())
}
/// Canonical SHA-1 for a nonrecursive Git tree. A directory compares as
/// "name/" but is encoded with its bare name and an unpadded mode.
pub fn git_tree_hash<'a>(
    entries: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> Result<Id> {
    let mut rows = Vec::new();
    let mut names = BTreeSet::new();
    for (name, mode, id) in entries {
        ensure!(
            !matches!(name, "" | "." | "..") && !name.contains(['/', '\0']) && names.insert(name),
            "invalid Git tree name"
        );
        ensure!(
            git_hash(id) && matches!(mode, "100644" | "100755" | "120000" | "160000" | "040000"),
            "invalid Git tree entry"
        );
        let key = if mode == "040000" {
            format!("{name}/")
        } else {
            name.to_owned()
        };
        rows.push((key, name, mode, id));
    }
    rows.sort_unstable_by(|x, y| x.0.cmp(&y.0));
    let mut bytes = Vec::new();
    for (_, name, mode, id) in rows {
        bytes.extend_from_slice(mode.trim_start_matches('0').as_bytes());
        bytes.push(b' ');
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&hex::decode(id)?);
    }
    Ok(git_object("tree", &bytes))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct File {
    pub repo: String,
    pub path: String,
    pub executable: bool,
    pub oid: String,
    pub size: u64,
}
impl File {
    pub fn destination(&self) -> String {
        format!("{}/{}", self.repo, self.path)
    }
}
pub type ReadObject = Arc<dyn Fn(&str) -> Result<Vec<u8>> + Send + Sync>;
#[derive(Clone)]
pub struct Tree {
    pub spec: ProjectSpec,
    pub files: Map<File>,
    pub total: u64,
    pub(super) roots: Roots,
    archive: Option<(Archive, ReadObject)>,
    // Retain only references to approved artifacts. Even after hundreds of
    // merges each reader keeps at most one decoded change set in memory.
    published: Map<(Id, usize)>,
    changes: Option<ReadObject>,
}
pub(super) fn git(root: &Path) -> Result<Command> {
    ensure!(
        root.is_absolute()
            && root.is_dir()
            && !root.is_symlink()
            && (root.join(".git").exists() || root.join("HEAD").is_file()),
        "invalid repository root"
    );
    let mut c = Command::new("/usr/bin/git");
    c.current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .args([
            "--no-pager",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.allow=never",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    Ok(c)
}
impl Tree {
    /// Stable local identifier for exactly the files exposed to a job.
    /// Paths include the repository name. The Git reader checks each blob
    /// against its object ID before returning file contents.
    pub fn fingerprint(&self) -> Id {
        let mut h = blake3::Hasher::new_derive_key("Kithrail pinned input tree v1");
        h.update(digest(&self.spec).as_bytes());
        for (path, file) in &self.files {
            h.update(&(path.len() as u64).to_le_bytes());
            h.update(path.as_bytes());
            h.update(file.oid.as_bytes());
            h.update(&file.size.to_le_bytes());
            h.update(&[u8::from(file.executable)]);
        }
        h.finalize().to_hex().to_string()
    }

    pub async fn open(spec: &ProjectSpec, roots: &Roots, limit: u64) -> Result<Self> {
        spec.check()?;
        let mut out = Self {
            spec: spec.clone(),
            files: Map::new(),
            total: 0,
            roots: roots.clone(),
            archive: None,
            published: Map::new(),
            changes: None,
        };
        for r in &spec.repos {
            let root = roots.get(&r.name).context("no local repository binding")?;
            ensure!(!r.inputs.is_empty(), "define explicit input paths");
            let mut c = git(root)?;
            let mut child = c
                .args([
                    "ls-tree",
                    "-r",
                    "-z",
                    "-l",
                    "--full-tree",
                    &r.revision,
                    "--",
                ])
                .args(&r.inputs)
                .spawn()?;
            let mut reader = BufReader::new(child.stdout.take().unwrap());
            let mut line = vec![];
            loop {
                line.clear();
                let n = (&mut reader).take(2048).read_until(0, &mut line).await?;
                if n == 0 {
                    break;
                }
                ensure!(line.pop() == Some(0), "unsupported Git path");
                let (meta, path) = std::str::from_utf8(&line)?
                    .split_once('\t')
                    .context("invalid Git tree")?;
                if !allowed(r, path) {
                    continue;
                }
                let parts: Vec<_> = meta.split_whitespace().collect();
                ensure!(
                    parts.len() == 4
                        && matches!(parts[0], "100644" | "100755")
                        && parts[1] == "blob",
                    "symlink, submodule or unsupported Git entry"
                );
                out.insert(
                    File {
                        repo: r.name.clone(),
                        path: path.into(),
                        executable: parts[0] == "100755",
                        oid: parts[2].into(),
                        size: parts[3].parse()?,
                    },
                    limit,
                )?;
            }
            ensure!(
                child.wait().await?.success(),
                "cannot read pinned Git tree for {}",
                r.name
            );
            ensure!(
                out.files.values().any(|f| f.repo == r.name),
                "no authorized files in {}",
                r.name
            );
        }
        Ok(out)
    }
    pub fn restore(
        spec: &ProjectSpec,
        archive: Archive,
        objects: ReadObject,
        limit: u64,
    ) -> Result<Self> {
        spec.check()?;
        ensure!(
            archive.spec == digest(spec) && archive.version == 1,
            "snapshot does not match approved spec"
        );
        let mut out = Self {
            spec: spec.clone(),
            files: Map::new(),
            total: 0,
            roots: Roots::new(),
            archive: None,
            published: Map::new(),
            changes: None,
        };
        for row in archive.index.values() {
            let f = &row.file;
            ensure!(
                spec.repos
                    .iter()
                    .any(|r| r.name == f.repo && allowed(r, &f.path))
                    && archive.index.get(&f.destination()) == Some(row),
                "snapshot path scope denied"
            );
            out.insert(f.clone(), limit)?;
        }
        out.archive = Some((archive, objects));
        Ok(out)
    }
    fn insert(&mut self, file: File, limit: u64) -> Result<()> {
        self.total = self
            .total
            .checked_add(file.size)
            .context("snapshot size overflow")?;
        ensure!(
            self.files.len() < 1_000_000
                && file.size <= MAX_FILE
                && self.total <= limit
                && file.destination().len() <= 1024
                && git_hash(&file.oid),
            "snapshot exceeds materialization limits"
        );
        ensure!(
            self.files.insert(file.destination(), file).is_none(),
            "duplicate input"
        );
        Ok(())
    }
    pub fn reader(&self) -> Reader<'_> {
        Reader {
            tree: Cow::Borrowed(self),
            batches: Map::new(),
            cached: None,
            change: None,
        }
    }

    /// Keep one pinned reader across authorized block requests from an isolated workspace.
    pub fn owned_reader(&self) -> Reader<'static> {
        Reader {
            tree: Cow::Owned(self.clone()),
            batches: Map::new(),
            cached: None,
            change: None,
        }
    }
    /// Reconstruct the authorized portion of an integration on a peer whose
    /// checkout still has the original commit. Inputs stay immutable. No Git
    /// fetch, external checkout, or temporary plaintext worktree is involved.
    pub async fn advance(
        mut self,
        history: Vec<&Candidate>,
        objects: ReadObject,
        limit: u64,
    ) -> Result<Self> {
        if history.is_empty() {
            return Ok(self);
        }
        self.changes = Some(objects.clone());
        for candidate in history {
            ensure!(
                candidate.spec == digest(&self.spec),
                "missing or stale integration"
            );
            let cs = artifact(&objects, &candidate.artifact)?;
            cs.validate(&self.spec, &candidate.task)?;
            cs.validate_sources(&self).await?;
            ensure!(
                cs.repositories() == candidate.changes,
                "unexpected integration scope"
            );
            for (name, base, head) in candidate.integration_revisions()? {
                let repo = self
                    .spec
                    .repos
                    .iter_mut()
                    .find(|r| r.name == name)
                    .context("unknown repository")?;
                ensure!(base == repo.revision, "unconfirmed repository revision");
                repo.revision = head.to_owned();
            }
            for change in &cs.changes {
                let dest = change.destination();
                if let Some(old) = self.files.remove(&dest) {
                    self.total -= old.size;
                }
                self.published.remove(&dest);
            }
            for (index, change) in cs.changes.iter().enumerate() {
                if let Some(bytes) = change.bytes()? {
                    self.insert(
                        File {
                            repo: change.repo.clone(),
                            path: change.path.clone(),
                            executable: change.executable,
                            oid: blob_hash(&bytes),
                            size: bytes.len() as u64,
                        },
                        limit,
                    )?;
                    self.published
                        .insert(change.destination(), (candidate.artifact.clone(), index));
                }
            }
        }
        Ok(self)
    }
}

struct Batch {
    proc: Child,
    stdout: BufReader<ChildStdout>,
}
impl Batch {
    fn new(path: &Path) -> Result<Self> {
        let mut proc = git(path)?
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .spawn()?;
        let stdout = BufReader::new(proc.stdout.take().unwrap());
        Ok(Self { proc, stdout })
    }
    async fn read(&mut self, file: &File) -> Result<Vec<u8>> {
        self.proc
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("{}\n", file.oid).as_bytes())
            .await?;
        let mut line = String::new();
        (&mut self.stdout).take(128).read_line(&mut line).await?;
        ensure!(
            line == format!("{} blob {}\n", file.oid, file.size),
            "missing or changed Git blob"
        );
        let mut data = vec![0; file.size as usize];
        self.stdout.read_exact(&mut data).await?;
        ensure!(self.stdout.read_u8().await? == b'\n', "invalid Git frame");
        Ok(data)
    }
}
fn artifact(objects: &ReadObject, id: &str) -> Result<ChangeSet> {
    let bytes = objects(id).context("waiting for the approved change set")?;
    ensure!(
        blake3::hash(&bytes).to_hex().as_str() == id,
        "corrupt publication artifact"
    );
    Ok(serde_json::from_slice(&bytes)?)
}
pub struct Reader<'a> {
    tree: Cow<'a, Tree>,
    batches: Map<Batch>,
    cached: Option<(Id, Vec<u8>)>,
    change: Option<(Id, ChangeSet)>,
}
impl Reader<'_> {
    pub async fn read(&mut self, key: &str) -> Result<Vec<u8>> {
        let f = self
            .tree
            .files
            .get(key)
            .context("unavailable snapshot path")?;
        let data = if let Some((id, index)) = self.tree.published.get(key) {
            if self.change.as_ref().is_none_or(|(cached, _)| cached != id) {
                let objects = self
                    .tree
                    .changes
                    .as_ref()
                    .context("publication source unavailable")?;
                self.change = Some((id.clone(), artifact(objects, id)?));
            }
            let edit = self
                .change
                .as_ref()
                .unwrap()
                .1
                .changes
                .get(*index)
                .context("missing publication file")?;
            ensure!(edit.destination() == key, "wrong publication path");
            edit.bytes()?.context("file was removed")?
        } else if let Some((archive, objects)) = &self.tree.archive {
            let row = archive.index.get(key).context("missing archived file")?;
            if self.cached.as_ref().is_none_or(|(id, _)| id != &row.chunk) {
                let chunk = objects(&row.chunk)?;
                ensure!(
                    blake3::hash(&chunk).to_hex().as_str() == row.chunk,
                    "corrupt archive chunk"
                );
                self.cached = Some((row.chunk.clone(), chunk));
            }
            let start = usize::try_from(row.offset)?;
            let end = start
                .checked_add(f.size as usize)
                .context("bad chunk length")?;
            self.cached
                .as_ref()
                .unwrap()
                .1
                .get(start..end)
                .context("truncated archive")?
                .to_vec()
        } else {
            if !self.batches.contains_key(&f.repo) {
                self.batches
                    .insert(f.repo.clone(), Batch::new(&self.tree.roots[&f.repo])?);
            }
            self.batches.get_mut(&f.repo).unwrap().read(f).await?
        };
        ensure!(blob_hash(&data) == f.oid, "blob integrity failure");
        Ok(data)
    }
}

impl Tree {
    /// Construct a shallow pack for a project tool that needs revision
    /// provenance. Explicit object IDs only. No graph walk, file bodies,
    /// host Git configuration, remotes, tags, hooks or previous commits.
    pub async fn metadata_pack(&self, repo: &str) -> Result<Vec<u8>> {
        use crate::import::read_git;
        ensure!(self.spec.git_metadata.contains(repo), "no metadata grant");
        let root = self
            .roots
            .get(repo)
            .context("metadata requires a local checkout")?;
        let revision = &self
            .spec
            .repos
            .iter()
            .find(|r| r.name == repo)
            .context("unknown repository")?
            .revision;
        ensure!(git_hash(revision), "invalid commit");
        let raw = read_git(
            root,
            &["rev-parse", "--verify", &format!("{revision}^{{tree}}")],
            80,
        )
        .await?
        .context("unknown tree")?;
        let tree = std::str::from_utf8(&raw)?.trim();
        ensure!(git_hash(tree), "invalid tree");
        let raw = read_git(
            root,
            &["ls-tree", "-r", "-d", "--format=%(objectname)", revision],
            16 * 1024 * 1024,
        )
        .await?
        .context("cannot list trees")?;
        let mut objects = BTreeSet::from([revision.as_str(), tree]);
        for id in std::str::from_utf8(&raw)?.lines() {
            ensure!(git_hash(id), "invalid child tree");
            objects.insert(id);
        }
        let mut ids = objects.iter().copied().collect::<Vec<_>>().join("\n");
        ids.push('\n');
        let mut pack = git(root)?
            .args([
                "pack-objects",
                "--stdout",
                "--window=0",
                "--no-reuse-delta",
                "--no-reuse-object",
                "--threads=1",
            ])
            .stdin(Stdio::piped())
            .spawn()?;
        let mut input = pack.stdin.take().context("missing pack input")?;
        let mut output = pack
            .stdout
            .take()
            .context("missing pack output")?
            .take(32 * 1024 * 1024 + 1);
        let mut bytes = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(45), async {
            tokio::try_join!(
                async move {
                    input.write_all(ids.as_bytes()).await?;
                    input.shutdown().await
                },
                output.read_to_end(&mut bytes)
            )?;
            ensure!(
                bytes.len() <= 32 * 1024 * 1024
                    && bytes.starts_with(b"PACK")
                    && pack.wait().await?.success(),
                "oversized or invalid metadata"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(bytes)
    }
}
