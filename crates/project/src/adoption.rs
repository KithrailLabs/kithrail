//! Read-only reconciliation. No index creation, patch application, fetch,
//! checkout, commit, hooks or push. Compare every path, mode and object ID
//! in the net change, including deletions and additions outside the inputs.
use super::*;
use crate::import::read_git;
use std::collections::BTreeMap;

async fn line(root: &Path, args: &[&str]) -> Result<String> {
    let raw = read_git(root, args, 1024)
        .await?
        .context("cannot inspect local branch")?;
    Ok(String::from_utf8(raw)?.trim().to_owned())
}
pub(super) async fn head(root: &Path, r: &Repository) -> Result<String> {
    let expected = format!("refs/heads/{}", r.branch);
    ensure!(
        line(root, &["symbolic-ref", "--quiet", "HEAD"]).await? == expected,
        "check out the pinned branch for {}",
        r.name
    );
    let hash = line(
        root,
        &["rev-parse", "--verify", &format!("{expected}^{{commit}}")],
    )
    .await?;
    ensure!(git_hash(&hash), "invalid branch head");
    Ok(hash)
}
fn mode(executable: bool) -> &'static str {
    if executable { "100755" } else { "100644" }
}
impl ChangeSet {
    pub async fn external_commits(
        &self,
        tree: &Tree,
        roots: &Roots,
    ) -> Result<Vec<ExternalCommit>> {
        self.validate(&tree.spec, &self.task)?;
        self.compare(tree)?;
        ensure!(
            !self.changes.is_empty() && !tree.spec.publish && !tree.spec.checks.is_empty(),
            "only checked proposals can be reconciled"
        );
        let mut result = vec![];
        let mut observed = vec![];
        for repo in &tree.spec.repos {
            let path = roots
                .get(&repo.name)
                .context("enroll an approved local checkout for every repository")?;
            let base = &repo.revision;
            let commit = head(path, repo).await?;
            observed.push((path, repo, commit.clone()));
            let mut expected = BTreeMap::new();
            for change in self
                .changes
                .iter()
                .filter(|change| change.repo == repo.name)
            {
                let empty = "0".repeat(40);
                let original = tree.files.get(&change.destination());
                let start = original.map(|f| mode(f.executable)).unwrap_or("000000");
                let before = original.map(|f| &f.oid).unwrap_or(&empty);
                let after = change.bytes()?.map(|bytes| blob_hash(&bytes));
                let end = if after.is_some() {
                    mode(change.executable)
                } else {
                    "000000"
                };
                let kind = if after.is_none() {
                    "D"
                } else if original.is_none() {
                    "A"
                } else {
                    "M"
                };
                let raw = format!(
                    ":{start} {end} {before} {} {kind}",
                    after.as_ref().unwrap_or(&empty)
                );
                expected.insert(change.path.as_str(), raw);
            }
            if expected.is_empty() {
                ensure!(
                    commit == *base,
                    "an unrelated repository advanced. Refresh and revalidate the proposal"
                );
                continue;
            }
            ensure!(
                commit != *base,
                "the approved change is not committed to {} on {}",
                repo.name,
                repo.branch
            );
            ensure!(
                read_git(path, &["merge-base", "--is-ancestor", base, &commit], 0)
                    .await?
                    .is_some(),
                "branch no longer descends from the reviewed base"
            );
            let delta = read_git(
                path,
                &[
                    "diff-tree",
                    "--raw",
                    "--no-renames",
                    "--no-commit-id",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--ignore-submodules=none",
                    "--no-abbrev",
                    "-r",
                    "-z",
                    base,
                    &commit,
                    "--",
                ],
                6 * 1024 * 1024,
            )
            .await?
            .context("cannot read committed changes")?;
            let mut fields = delta
                .strip_suffix(&[0])
                .context("committed contents do not match this proposal")?
                .split(|b| *b == 0);
            while let Some(item) = fields.next() {
                let name = std::str::from_utf8(fields.next().context("incomplete Git metadata")?)?;
                ensure!(
                    expected
                        .remove(name)
                        .is_some_and(|metadata| metadata.as_bytes() == item),
                    "the commit contains unrelated changes or differs from the approved bytes or file modes"
                );
            }
            ensure!(
                expected.is_empty(),
                "the commit is missing an approved change"
            );
            let tree = line(
                path,
                &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
            )
            .await?;
            ensure!(git_hash(&tree), "invalid committed tree");
            result.push(ExternalCommit {
                repo: repo.name.clone(),
                base: base.clone(),
                commit,
                tree,
            });
        }
        for (path, repo, commit) in observed {
            ensure!(
                head(path, repo).await? == commit,
                "a branch moved during verification"
            );
        }
        Ok(result)
    }
}
