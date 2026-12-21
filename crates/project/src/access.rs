//! Local-only access preview. Use the same pinned Git tree, exclusions and
//! ChangeSet edit policy as execution. No blob contents or paths outside the
//! approved source view enter the response.
use super::*;
use crate::import::read_git;

const PAGE: usize = 32;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AccessFilter {
    pub offset: usize,
    pub query: String,
    pub writable_only: bool,
}

#[derive(Serialize)]
pub struct AccessEntry {
    pub path: String,
    pub bytes: u64,
    pub writable: bool,
    pub protected: bool,
}

#[derive(Serialize)]
pub struct AccessPage {
    pub expected: Id,
    pub files: usize,
    pub bytes: u64,
    pub writable: usize,
    pub writable_bytes: u64,
    pub matches: usize,
    pub offset: usize,
    pub entries: Vec<AccessEntry>,
}

impl Tree {
    /// For a guided single-checkout import, catch misspelled exceptions
    /// before enrolling the checkout. Exclusions can be directories or
    /// symlinks that never appear in Tree::files. Ask Git for their names
    /// only, with literal path arguments against the pinned commit.
    pub async fn check_import_paths(&self) -> Result<()> {
        let [repo] = self.spec.repos.as_slice() else {
            anyhow::bail!("select one repository for a guided import")
        };
        let prefix = format!("{}/", repo.name);
        for path in &self.spec.protected_paths {
            let relative_path = path.strip_prefix(&prefix).unwrap_or(path);
            let matched = [path.as_str(), relative_path].into_iter().any(|p| {
                let key = format!("{prefix}{p}");
                let folder = format!("{key}/");
                self.files.contains_key(&key)
                    || self
                        .files
                        .range(folder.clone()..)
                        .next()
                        .is_some_and(|(k, _)| k.starts_with(&folder))
            });
            ensure!(
                matched,
                "read-only path matches no selected file in the pinned commit. Check the spelling and use a literal path"
            );
        }
        if repo.excluded.is_empty() {
            return Ok(());
        }
        ensure!(repo.excluded.len() <= 512, "too many guided exclusions");
        let root = self.roots.get(&repo.name).context("no local checkout")?;
        for group in repo.excluded.chunks(32) {
            let mut args = vec![
                "ls-tree",
                "--full-tree",
                "--name-only",
                "-z",
                &repo.revision,
                "--",
            ];
            for path in group {
                ensure!(
                    within(path, &repo.inputs),
                    "keep excluded paths within a readable directory"
                );
                args.push(path.as_str());
            }
            let raw = read_git(root, &args, 128 * 1024)
                .await?
                .context("cannot confirm the excluded paths")?;
            let names: BTreeSet<_> = raw.split(|b| *b == 0).collect();
            ensure!(
                group.iter().all(|p| names.contains(p.as_bytes())),
                "excluded path missing from the pinned commit. Check the spelling and use a literal path"
            );
        }
        Ok(())
    }

    pub fn access_page(&self, filter: &AccessFilter) -> Result<AccessPage> {
        let [repo] = self.spec.repos.as_slice() else {
            anyhow::bail!("select one repository to preview access")
        };
        ensure!(filter.query.len() <= 1024, "file search is too long");
        let query = filter.query.trim().to_lowercase();
        let mut result = AccessPage {
            expected: self.fingerprint(),
            files: self.files.len(),
            bytes: self.total,
            writable: 0,
            writable_bytes: 0,
            matches: 0,
            offset: filter.offset,
            entries: vec![],
        };
        for file in self.files.values() {
            let writable = editable(&self.spec, repo, &file.path);
            if writable {
                result.writable += 1;
                result.writable_bytes += file.size;
            }
            if (filter.writable_only && !writable)
                || (!query.is_empty() && !file.path.to_lowercase().contains(&query))
            {
                continue;
            }
            if result.matches >= filter.offset && result.entries.len() < PAGE {
                result.entries.push(AccessEntry {
                    path: file.path.clone(),
                    bytes: file.size,
                    writable,
                    protected: protected(&self.spec, &repo.name, &file.path),
                });
            }
            result.matches += 1;
        }
        ensure!(
            result.offset <= result.matches,
            "file list changed. Start at the first page"
        );
        Ok(result)
    }
}
