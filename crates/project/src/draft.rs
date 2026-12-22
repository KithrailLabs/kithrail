//! Multi-turn editing of an immutable, already scoped project tree.
//! Drafts have their own wire shape and can never be submitted as candidates.
use super::*;
mod advance;
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftEdits {
    version: u16,
    spec: Id,
    task: Id,
    round: u32,
    edits: Vec<Edit>,
    /// Version 2 stores the original content ID and mode for each edit.
    /// A null entry means this is a creation at a previously absent path.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    originals: Map<Option<(Id, bool)>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replace {
    find: String,
    replace: String,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ReadRange {
    line: Option<usize>,
    offset: Option<usize>,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Query {
    query: String,
    after: String,
    offset: Option<usize>,
    paths_only: bool,
}

fn args<T: for<'de> Deserialize<'de>>(input: &str) -> Result<T> {
    serde_json::from_str(if input.trim().is_empty() { "{}" } else { input })
        .context("expected a JSON object in arguments")
}
fn key(e: &Edit) -> String {
    format!("{}/{}", e.repo, e.path)
}
fn text(bytes: Vec<u8>) -> Result<String> {
    ensure!(
        !bytes.contains(&0),
        "binary input requires an authorized asset tool"
    );
    String::from_utf8(bytes).context("source must be UTF-8")
}

impl DraftEdits {
    pub fn new(tree: &Tree, task: &str, round: u32) -> Self {
        Self {
            version: 1,
            spec: digest(&tree.spec),
            task: task.into(),
            round,
            edits: vec![],
            originals: Map::new(),
        }
    }
    pub fn pinned(tree: &Tree, task: &str, round: u32) -> Self {
        Self {
            version: 2,
            ..Self::new(tree, task, round)
        }
    }
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }
    pub fn contains(&self, path: &str) -> bool {
        self.edit(path).is_some()
    }
    /// Source text only. Rebuilding a failed candidate never carries across
    /// generated files, executable bits, the prior summary or its verdict.
    pub async fn for_correction(
        tree: &Tree,
        task: &str,
        round: u32,
        cs: &ChangeSet,
    ) -> Result<Self> {
        let source = Self::from_source(cs, &tree.spec, task, round)?;
        cs.validate_sources(tree).await?;
        let mut draft = Self::pinned(tree, task, round);
        draft.stage(tree, source.edits).await?;
        Ok(draft)
    }
    pub fn staged_text(&self, path: &str) -> Option<&str> {
        self.edit(path)
            .filter(|e| !e.remove)
            .map(|e| e.content.as_str())
    }
    /// Only a single non-deletion can use the narrow creation prompt on
    /// recovery. Additional staged files require the full editing protocol.
    pub fn single_text(&self, path: &str) -> Option<&str> {
        if self.edits.len() != 1 {
            return None;
        }
        self.staged_text(path)
    }
    pub fn only_replaces(&self, files: &[&File]) -> bool {
        self.edits
            .iter()
            .all(|e| !e.remove && files.iter().any(|f| f.repo == e.repo && f.path == e.path))
    }
    pub fn state(&self) -> Value {
        json!(
            self.edits
                .iter()
                .map(|e| json!({"path":key(e),"delete":e.remove,"bytes":e.content.len()}))
                .collect::<Vec<_>>()
        )
    }
    pub async fn restore(tree: &Tree, task: &str, round: u32, bytes: &[u8]) -> Result<Self> {
        let draft: Self = serde_json::from_slice(bytes)?;
        ensure!(
            draft.task == task
                && draft.round == round
                && draft.spec == digest(&tree.spec)
                && match draft.version {
                    1 => draft.originals.is_empty(),
                    2 =>
                        draft.originals.len() == draft.edits.len()
                            && draft.edits.iter().all(|e| {
                                let path = key(e);
                                draft.originals.get(&path) == Some(&Self::original(tree, &path))
                            }),
                    _ => false,
                },
            "obsolete draft"
        );
        if !draft.edits.is_empty() {
            draft
                .candidate(tree, "Resumed staged edits".into())?
                .validate_sources(tree)
                .await?;
        }
        Ok(draft)
    }
    pub fn candidate(&self, tree: &Tree, summary: String) -> Result<ChangeSet> {
        ensure!(
            self.spec == digest(&tree.spec),
            "project changed during editing"
        );
        ChangeSet::create(
            tree,
            &self.task,
            Proposal {
                summary,
                edits: self.edits.clone(),
            },
        )
    }
    pub fn unstage(&mut self, path: &str) -> Result<()> {
        let n = self
            .edits
            .iter()
            .position(|e| key(e) == path)
            .context("no edit to discard at this path")?;
        self.edits.remove(n);
        self.originals.remove(path);
        Ok(())
    }
    fn edit(&self, path: &str) -> Option<&Edit> {
        self.edits.iter().find(|e| key(e) == path)
    }
    async fn contents(&self, tree: &Tree, path: &str) -> Result<String> {
        if let Some(e) = self.edit(path) {
            ensure!(!e.remove, "this file is staged for deletion");
            return Ok(e.content.clone());
        }
        let f = tree.files.get(path).context("unknown project input")?;
        ensure!(f.size <= MAX_BODY as u64, "file exceeds text editing limit");
        text(tree.reader().read(path).await?)
    }
    /// Apply a full replacement to the current draft. A correction may undo
    /// just one rejected file while keeping changes in the other files.
    pub async fn stage_replacement(&mut self, tree: &Tree, edit: Edit) -> Result<bool> {
        ensure!(
            self.spec == digest(&tree.spec) && !edit.remove,
            "expected a replacement on the pinned tree"
        );
        let repo = tree
            .spec
            .repos
            .iter()
            .find(|r| r.name == edit.repo)
            .context("unknown repository")?;
        ensure!(editable(&tree.spec, repo, &edit.path), "file is read-only");
        let path = key(&edit);
        if self.staged_text(&path) == Some(edit.content.as_str()) {
            return Ok(false);
        }
        if tree
            .files
            .get(&path)
            .is_some_and(|f| blob_hash(edit.content.as_bytes()) == f.oid)
        {
            if !self.contains(&path) {
                return Ok(false);
            }
            self.unstage(&path)?;
        } else {
            self.stage(tree, vec![edit]).await?;
        }
        Ok(true)
    }
    /// Merge one atomic batch. Invalid batches leave all prior edits intact.
    pub async fn stage(&mut self, tree: &Tree, edits: Vec<Edit>) -> Result<()> {
        ensure!(
            !edits.is_empty() && edits.len() <= 256,
            "expected 1 to 256 edits"
        );
        let mut updated = self.clone();
        let mut names = BTreeSet::new();
        for edit in edits {
            let path = key(&edit);
            ensure!(names.insert(path.clone()), "duplicate edit");
            if updated.version == 2 {
                let original = Self::original(tree, &path);
                updated.originals.insert(path.clone(), original);
            }
            if let Some(old) = updated.edits.iter_mut().find(|e| key(e) == path) {
                *old = edit;
            } else {
                updated.edits.push(edit);
            }
        }
        ensure!(
            updated.edits.len() <= 256,
            "split this task into smaller changes"
        );
        // The encrypted store keys drafts by their serialized bytes. Moving
        // identical edits into a different order cannot earn another attempt.
        updated
            .edits
            .sort_by(|a, b| (&a.repo, &a.path).cmp(&(&b.repo, &b.path)));
        updated
            .candidate(tree, "Staged project edits".into())?
            .validate_sources(tree)
            .await?;
        *self = updated;
        Ok(())
    }
    /// Literal replacement intentionally fails on ambiguous and overlapping matches.
    pub async fn replace(&mut self, tree: &Tree, path: &str, arguments: &str) -> Result<Value> {
        let (repo, relative) = path.split_once('/').context("expected repo/path")?;
        let spec = tree
            .spec
            .repos
            .iter()
            .find(|r| r.name == repo)
            .context("unknown repository")?;
        ensure!(editable(&tree.spec, spec, relative), "file is read-only");
        let Replace {
            mut find,
            mut replace,
        } = args(arguments)?;
        ensure!(!find.is_empty(), "provide the exact original text");
        let mut content = self.contents(tree, path).await?;
        // Models frequently normalize newlines in JSON. Preserve existing CRLF
        // in files with a consistent newline convention, including inserted lines.
        if content.contains("\r\n") && !content.replace("\r\n", "").contains('\n') {
            let crlf = |s: String| s.replace("\r\n", "\n").replace('\n', "\r\n");
            find = crlf(find);
            replace = crlf(replace);
        }
        let at = content
            .find(&find)
            .context("text not found, read the exact current contents")?;
        ensure!(
            content.rfind(&find) == Some(at),
            "ambiguous match, include more context"
        );
        ensure!(find != replace, "replacement has no effect");
        let line = 1 + content[..at].bytes().filter(|b| *b == b'\n').count();
        content.replace_range(at..at + find.len(), &replace);
        let edit = Edit {
            repo: repo.into(),
            path: relative.into(),
            content,
            remove: false,
        };
        self.stage(tree, vec![edit]).await?;
        truncate(&mut replace, 512);
        Ok(json!({"path":path,"line":line,"inserted":replace}))
    }
    pub async fn read(
        &self,
        tree: &Tree,
        path: &str,
        arguments: &str,
        budget: usize,
    ) -> Result<Value> {
        let range: ReadRange = args(arguments)?;
        let body = self.contents(tree, path).await?;
        let at = match (range.line, range.offset) {
            (Some(0), _) | (Some(_), Some(_)) => {
                anyhow::bail!("use one 1-based line or a 0-based byte offset")
            }
            (Some(1) | None, None) => 0,
            (Some(line), None) => {
                body.match_indices('\n')
                    .nth(line - 2)
                    .context("line outside file")?
                    .0
                    + 1
            }
            (_, Some(offset)) => offset,
        };
        ensure!(
            body.is_char_boundary(at) && at <= body.len(),
            "invalid UTF-8 byte offset"
        );
        let mut end = body.floor_char_boundary(at.saturating_add(budget.max(8)).min(body.len()));
        if end < body.len()
            && let Some(n) = body[at..end].rfind('\n')
            && n > budget / 2
        {
            end = at + n + 1;
        }
        let line = 1 + body[..at].bytes().filter(|b| *b == b'\n').count();
        Ok(
            json!({"path":path,"line":line,"offset":at,"text":&body[at..end],"next_offset":(end<body.len()).then_some(end)}),
        )
    }
    /// A cursor without an offset continues after a complete file. With
    /// an offset, resume in the same file at its next unreported match.
    pub async fn search(
        &self,
        tree: &Tree,
        prefix: &str,
        arguments: &str,
        budget: usize,
    ) -> Result<Value> {
        let Query {
            query,
            after,
            offset,
            paths_only,
        } = args(arguments)?;
        ensure!(
            (1..=256).contains(&query.len()) && !query.contains(['\n', '\r', '\0']),
            "expected a short one-line literal query"
        );
        let mut reader = tree.reader();
        let mut keys: BTreeSet<_> = tree.files.keys().cloned().collect();
        keys.extend(self.edits.iter().map(key));
        ensure!(
            offset.is_none() || !paths_only && keys.contains(&after) && after.starts_with(prefix),
            "invalid search cursor"
        );
        let mut remaining = budget;
        let mut visited = 0;
        let mut bytes = 0;
        let mut last = None;
        let mut more = false;
        let mut hits = vec![];
        let mut next_offset = None;
        'files: for name in keys.iter().filter(|k| {
            k.starts_with(prefix) && (*k > &after || (*k == &after && offset.is_some()))
        }) {
            if visited >= 512
                || bytes >= 8 * 1024 * 1024
                || (!hits.is_empty() && remaining < 128)
                || hits.len() >= 24
            {
                more = true;
                break;
            }
            visited += 1;
            last = Some(name);
            let staged = self.edit(name);
            if staged.is_some_and(|e| e.remove) {
                continue;
            }
            if paths_only {
                if name.contains(&query) {
                    let hit = json!({"path":name});
                    remaining = remaining.saturating_sub(serde_json::to_vec(&hit)?.len());
                    hits.push(hit);
                }
                continue;
            }
            let source;
            let body = if let Some(e) = staged {
                e.content.as_str()
            } else {
                let f = &tree.files[name];
                if f.size > MAX_BODY as u64 {
                    continue;
                }
                let Ok(v) = text(reader.read(name).await?) else {
                    bytes += f.size;
                    continue;
                };
                source = v;
                &source
            };
            bytes += body.len() as u64;
            let resume = if name == &after {
                offset.unwrap_or_default()
            } else {
                0
            };
            ensure!(body.is_char_boundary(resume), "invalid UTF-8 continuation");
            let (mut line, mut prev) = (1usize, 0usize);
            for (idx, _) in body[resume..].match_indices(&query) {
                let at = resume + idx;
                line += body[prev..at].bytes().filter(|b| *b == b'\n').count();
                prev = at;
                let start = body.ceil_char_boundary(at.saturating_sub(96));
                let end = body.floor_char_boundary((at + query.len() + 120).min(body.len()));
                let hit = json!({"path":name,"line":line,"offset":at,"excerpt":&body[start..end]});
                let size = serde_json::to_vec(&hit)?.len();
                if hits.len() >= 24 || (!hits.is_empty() && size > remaining) {
                    more = true;
                    next_offset = Some(at);
                    break 'files;
                }
                remaining = remaining.saturating_sub(size);
                hits.push(hit);
            }
        }
        Ok(
            json!({"matches":hits,"scanned_files":visited,"continue_after":if more{last}else{None},"continue_offset":next_offset}),
        )
    }
}

impl ChangeSet {
    pub async fn validate_sources(&self, tree: &Tree) -> Result<()> {
        self.compare(tree)?;
        let mut reader = tree.reader();
        let mut size = 0;
        for change in &self.changes {
            if change.before.is_none() || change.producer.is_some() {
                continue;
            }
            let dest = change.destination();
            size += tree.files[&dest].size;
            ensure!(
                size <= 2 * MAX_BODY as u64,
                "source files exceed review limit"
            );
            text(reader.read(&dest).await?)?;
        }
        Ok(())
    }
}
