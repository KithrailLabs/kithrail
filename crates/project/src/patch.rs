//! Produce an inspectable patch from immutable inputs. Git only sees private
//! data files named "before" and "after". No worktree, filters or host
//! repository configuration participate in this operation.
use super::*;
use std::time::Duration;
#[cfg(unix)]
use std::{os::unix::fs::PermissionsExt, process::Stdio};
#[cfg(unix)]
use tokio::{io::AsyncReadExt, process::Command};

mod text;

const PATCH_LIMIT: usize = 10 * 1024 * 1024;

/// A deterministic size or section limit. Callers can distinguish an
/// unsuitable reviewer from an interrupted read or failed Git invocation.
#[derive(Debug)]
pub struct PatchCapacity(&'static str);

impl std::fmt::Display for PatchCapacity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for PatchCapacity {}

fn path_name(prefix: char, path: &str) -> String {
    let mut out = format!("\"{prefix}/");
    for b in path.bytes() {
        match b {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(char::from(b));
            }
            32..=126 => out.push(char::from(b)),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push('"');
    out
}
async fn diff(change: &Change, old: Option<Vec<u8>>, budget: usize) -> Result<String> {
    let new = change.bytes()?;
    if let Some(patch) = text::render(
        &change.path,
        change.executable,
        old.as_deref(),
        new.as_deref(),
    ) {
        ensure!(
            patch.len() <= budget,
            PatchCapacity("patch exceeds preview limit")
        );
        return Ok(patch);
    }
    // Only the in-process text renderer is available without a verified Git executable.
    #[cfg(windows)]
    anyhow::bail!("This change requires a binary patch preview on a Linux or macOS peer");
    #[cfg(unix)]
    git_diff(change, old, new, budget).await
}
#[cfg(unix)]
async fn git_diff(
    change: &Change,
    old: Option<Vec<u8>>,
    new: Option<Vec<u8>>,
    budget: usize,
) -> Result<String> {
    let tmp = tempfile::tempdir()?;
    std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700))?;
    let mut left = "/dev/null";
    let mut right = "/dev/null";
    if let Some(bytes) = old {
        left = "before";
        tokio::fs::write(tmp.path().join(left), bytes).await?;
    }
    if let Some(bytes) = new {
        right = "after";
        tokio::fs::write(tmp.path().join(right), bytes).await?;
    }
    let mut child = Command::new("/usr/bin/git")
        .current_dir(tmp.path())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env(
            "GIT_CEILING_DIRECTORIES",
            tmp.path().parent().context("invalid staging area")?,
        )
        .args([
            "--no-pager",
            "diff",
            "--no-index",
            "--no-prefix",
            "--no-color",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--",
            left,
            right,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut raw = Vec::new();
    child
        .stdout
        .take()
        .context("missing patch output")?
        .take((budget + 1) as u64)
        .read_to_end(&mut raw)
        .await?;
    ensure!(
        raw.len() <= budget,
        PatchCapacity("patch too large for preview. Export the artifact instead")
    );
    ensure!(
        child.wait().await?.code() == Some(1),
        "Git could not render this change"
    );
    let patch = String::from_utf8(raw).context("export the artifact for non-UTF-8 data")?;
    let a = path_name('a', &change.path);
    let b = path_name('b', &change.path);
    let mut result = format!("diff --git {a} {b}\n");
    let mut body = false;
    let mut lines = patch.split_inclusive('\n');
    ensure!(
        lines.next().is_some_and(|s| s.starts_with("diff --git ")),
        "invalid diff header"
    );
    for line in lines {
        if line.starts_with("@@ ") || line == "GIT binary patch\n" {
            body = true;
        }
        if body {
            result.push_str(line);
        } else if line == "--- before\n" {
            result.push_str(&format!("--- {a}\n"));
        } else if line == "+++ after\n" {
            result.push_str(&format!("+++ {b}\n"));
        } else if change.executable && line.ends_with(" 100644\n") {
            result.push_str(line.trim_end_matches(" 100644\n"));
            result.push_str(" 100755\n");
        } else {
            result.push_str(line);
        }
    }
    Ok(result)
}

impl ChangeSet {
    pub async fn patch(&self, tree: &Tree, repo: &str) -> Result<String> {
        self.validate(&tree.spec, &self.task)?;
        self.compare(tree)?;
        let mut reader = tree.reader();
        let mut patch = String::new();
        let mut size = 0;
        for change in self.changes.iter().filter(|f| f.repo == repo) {
            let previous = if let Some(hash) = &change.before {
                let dest = change.destination();
                size += tree.files[&dest].size;
                ensure!(
                    size <= 32 * 1024 * 1024,
                    "diff inputs too large for preview"
                );
                let old = reader.read(&dest).await?;
                ensure!(blob_hash(&old) == *hash, "different pinned file");
                Some(old)
            } else {
                None
            };
            let remaining = PATCH_LIMIT.saturating_sub(patch.len());
            let body =
                tokio::time::timeout(Duration::from_secs(10), diff(change, previous, remaining))
                    .await??;
            ensure!(
                body.len() <= remaining,
                PatchCapacity("patch exceeds preview limit")
            );
            patch.push_str(&body);
        }
        ensure!(!patch.is_empty(), "this repository has no changes");
        Ok(patch)
    }
}

impl ChangeSet {
    /// Supply all source hunks, including deleted lines. Generated outputs
    /// are independently regenerated and summarized by content hash. Chunk
    /// boundaries prefer whole files and then complete lines. Never truncate.
    pub async fn review_parts(
        &self,
        tree: &Tree,
        budget: usize,
        limit: usize,
    ) -> Result<Vec<String>> {
        ensure!(
            budget >= 256 && limit > 0,
            PatchCapacity("insufficient review capacity")
        );
        self.validate(&tree.spec, &self.task)?;
        self.validate_sources(tree).await?;
        let mut parts = vec![String::new()];
        let mut add = |mut entry: &str, path: &str| -> Result<()> {
            while !entry.is_empty() {
                let last = parts.last_mut().unwrap();
                let room = budget.saturating_sub(last.len());
                if entry.len() <= room {
                    last.push_str(entry);
                    break;
                }
                if !last.is_empty() && entry.len() <= budget {
                    ensure!(
                        parts.len() < limit,
                        PatchCapacity(
                            "complete review requires a larger context or a smaller change"
                        )
                    );
                    parts.push(entry.to_owned());
                    break;
                }
                let max = entry.floor_char_boundary(room);
                let take = entry[..max]
                    .rfind('\n')
                    .map(|n| n + 1)
                    .filter(|n| *n >= max / 2)
                    .unwrap_or(max);
                last.push_str(&entry[..take]);
                entry = &entry[take..];
                ensure!(
                    parts.len() < limit,
                    PatchCapacity("review exceeds authorized model turns")
                );
                let next = format!("Continued {path}\n");
                ensure!(
                    next.len() < budget / 2,
                    PatchCapacity("path exceeds review context")
                );
                parts.push(next);
            }
            Ok(())
        };
        // A document's summary contains the deliverable. Code reviewers
        // inspect the actual patches without seeing the author's claims.
        if self.changes.is_empty() {
            add(&format!("{}\n", self.summary), "summary")?;
        }
        let mut reader = tree.reader();
        for change in &self.changes {
            let path = change.destination();
            if let Some(producer) = &change.producer {
                let data = change.bytes()?.context("missing generated output")?;
                add(
                    &format!(
                        "{path} reproduced by {producer}, {} bytes, BLAKE3 {}\n",
                        data.len(),
                        blake3::hash(&data)
                    ),
                    &path,
                )?;
            } else {
                let old = if change.before.is_some() {
                    Some(reader.read(&path).await?)
                } else {
                    None
                };
                let upper = budget.saturating_mul(limit).min(PATCH_LIMIT);
                let patch = tokio::time::timeout(Duration::from_secs(10), diff(change, old, upper))
                    .await??;
                ensure!(
                    !patch.contains("\nGIT binary patch\n"),
                    "binary changes require independent asset review"
                );
                add(&format!("\n{path}\n{patch}"), &path)?;
            }
        }
        Ok(parts)
    }
}
