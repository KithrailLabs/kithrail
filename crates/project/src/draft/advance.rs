//! Moving drafts across a signed publication. The caller checks the
//! publication chain and authorization. This layer checks each source file.
use super::*;

impl DraftEdits {
    pub(super) fn original(tree: &Tree, path: &str) -> Option<(Id, bool)> {
        tree.files.get(path).map(|f| (f.oid.clone(), f.executable))
    }

    pub fn from_source(cs: &ChangeSet, spec: &ProjectSpec, task: &str, round: u32) -> Result<Self> {
        cs.validate(spec, task)?;
        let mut originals = Map::new();
        let mut edits = Vec::new();
        for change in cs.changes.iter().filter(|c| c.producer.is_none()) {
            let before = change.before.clone().map(|id| (id, change.executable));
            originals.insert(change.destination(), before);
            let bytes = change.bytes()?;
            edits.push(Edit {
                repo: change.repo.clone(),
                path: change.path.clone(),
                remove: bytes.is_none(),
                content: String::from_utf8(bytes.unwrap_or_default())?,
            });
        }
        ensure!(
            !edits.is_empty() && edits.len() <= 256,
            "invalid number of source edits"
        );
        Ok(Self {
            version: 2,
            spec: cs.spec.clone(),
            task: task.to_owned(),
            round,
            edits,
            originals,
        })
    }

    /// Carry only edits whose exact inputs still exist, including the mode.
    /// A conflicting creation, deletion or replacement goes back to the
    /// agent for a fresh decision. This function never merges text.
    pub async fn advance(
        self,
        tree: &Tree,
        previous: &ProjectSpec,
        task: &str,
        round: u32,
    ) -> Result<(Self, Vec<String>)> {
        ensure!(
            self.version == 2
                && self.task == task
                && self.round == round
                && self.spec == digest(previous)
                && self.edits.len() <= 256
                && self.originals.len() == self.edits.len(),
            "cannot confirm the source of these edits"
        );
        let mut revised = previous.clone();
        for (repo, next) in revised.repos.iter_mut().zip(&tree.spec.repos) {
            repo.revision.clone_from(&next.revision);
        }
        ensure!(
            revised == tree.spec && revised != *previous,
            "project policy or inputs changed"
        );
        let mut kept = Vec::new();
        let mut conflicts = Vec::new();
        let mut pins = self.originals;
        for edit in self.edits {
            let path = key(&edit);
            let repo = tree
                .spec
                .repos
                .iter()
                .find(|r| r.name == edit.repo)
                .context("unknown repository")?;
            ensure!(
                editable(&tree.spec, repo, &edit.path),
                "edit outside authorized sources"
            );
            let pin = pins
                .remove(&path)
                .context("missing or duplicate input pin")?;
            if pin == Self::original(tree, &path) {
                kept.push(edit);
            } else {
                conflicts.push(path);
            }
        }
        let mut draft = Self::pinned(tree, task, round);
        if !kept.is_empty() {
            draft.stage(tree, kept).await?;
        }
        Ok((draft, conflicts))
    }
}
