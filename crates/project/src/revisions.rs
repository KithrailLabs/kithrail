//! Preview new, already committed inputs without checking out a branch.
//! The comparison has the same path and size limits as an ordinary snapshot.
use super::*;
use crate::{adoption::head, import::read_git};

const PAGE: usize = 64;

#[derive(Debug, Serialize)]
pub struct HeadChange {
    pub name: String,
    pub branch: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Serialize)]
pub struct InputChange {
    pub path: String,
    pub status: &'static str,
    pub old_bytes: Option<u64>,
    pub new_bytes: Option<u64>,
    pub executable_changed: bool,
}

#[derive(Debug, Serialize)]
pub struct RevisionPage {
    pub heads: Vec<HeadChange>,
    pub files: usize,
    pub bytes: u64,
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub offset: usize,
    pub changes: Vec<InputChange>,
}

pub struct RevisionPreview {
    pub spec: ProjectSpec,
    pub page: RevisionPage,
}

pub async fn compare_revisions(
    spec: &ProjectSpec,
    roots: &Roots,
    limit: u64,
    offset: usize,
) -> Result<RevisionPreview> {
    spec.check()?;
    ensure!(
        !spec.repos.is_empty() && !spec.publish,
        "select a proposal-mode Git project"
    );
    let mut next = spec.clone();
    let mut heads = vec![];
    for r in &mut next.repos {
        let root = roots.get(&r.name).context("missing approved checkout")?;
        let current = head(root, r).await?;
        if current != r.revision {
            ensure!(
                read_git(
                    root,
                    &["merge-base", "--is-ancestor", &r.revision, &current],
                    0
                )
                .await?
                .is_some(),
                "the current branch of {} must descend from its pinned revision",
                r.name
            );
            heads.push(HeadChange {
                name: r.name.clone(),
                branch: r.branch.clone(),
                from: r.revision.clone(),
                to: current.clone(),
            });
            r.revision = current;
        }
    }

    let before = Tree::open(spec, roots, limit).await?;
    let after = Tree::open(&next, roots, limit).await?;
    let mut page = RevisionPage {
        heads,
        files: after.files.len(),
        bytes: after.total,
        added: 0,
        modified: 0,
        removed: 0,
        offset,
        changes: vec![],
    };
    let paths: BTreeSet<_> = before.files.keys().chain(after.files.keys()).collect();
    for path in paths {
        let old = before.files.get(path);
        let new = after.files.get(path);
        if old == new {
            continue;
        }
        let n = page.added + page.modified + page.removed;
        let status = match (old, new) {
            (Some(_), None) => {
                page.removed += 1;
                "removed"
            }
            (None, Some(_)) => {
                page.added += 1;
                "added"
            }
            _ => {
                page.modified += 1;
                "modified"
            }
        };
        if n >= offset && page.changes.len() < PAGE {
            page.changes.push(InputChange {
                path: path.clone(),
                status,
                old_bytes: old.map(|f| f.size),
                new_bytes: new.map(|f| f.size),
                executable_changed: old
                    .zip(new)
                    .is_some_and(|(a, b)| a.executable != b.executable),
            });
        }
    }
    ensure!(
        offset == 0 || !page.changes.is_empty(),
        "invalid input preview page"
    );
    // Every operation is anchored to immutable object IDs. If a branch
    // moves while we are reading trees, require a fresh preview.
    for r in &next.repos {
        ensure!(
            head(&roots[&r.name], r).await? == r.revision,
            "branch moved while checking local inputs"
        );
    }
    Ok(RevisionPreview { spec: next, page })
}
