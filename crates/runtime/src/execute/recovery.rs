//! Restore a single pinned recovery point before opening a provider turn.
//! A final prepared change interrupted before submission may be replayed.
//! Voluntary continuations and rejected changes always need a fresh decision.
use super::*;

pub(crate) enum Work {
    Draft {
        edits: DraftEdits,
        changed: Vec<String>,
    },
    Prepared(ChangeSet),
}

impl Runtime {
    async fn recover_attempt(&self, v: &View, t: &Task, tree: &Tree, a: &Attempt) -> Result<Work> {
        if let Some(original) = v.previous_inputs(t, a) {
            let correction = v.correction(a);
            let id = correction
                .map(|c| &c.artifact)
                .or(a.artifact.as_ref())
                .context("missing prior source")?;
            let bytes = self.db.get(&v.project, id)?;
            let continuation = v.next_step(a).is_some();
            let draft = if !continuation && let Ok(cs) = serde_json::from_slice::<ChangeSet>(&bytes)
            {
                ensure!(
                    serde_json::to_vec(&cs)? == bytes
                        && correction.is_none_or(|c| c.changes == cs.repositories()),
                    "invalid previous change"
                );
                DraftEdits::from_source(&cs, &original, &t.id, t.round)?
            } else {
                let old: DraftEdits = serde_json::from_slice(&bytes)?;
                ensure!(
                    correction.is_none()
                        && serde_json::to_vec(&old)? == bytes
                        && (!continuation || !old.is_empty()),
                    "invalid previous draft"
                );
                old
            };
            let (edits, changed) = draft.advance(tree, &original, &t.id, t.round).await?;
            // Even an interrupted, already prepared submission must return to
            // a model when the base moves. No prior execution is reused.
            return Ok(Work::Draft { edits, changed });
        }
        if let Some(c) = v.correction(a) {
            let change = self.load_change(v, c)?;
            let draft = DraftEdits::for_correction(tree, &t.id, t.round, &change).await?;
            return Ok(Work::Draft {
                edits: draft,
                changed: vec![],
            });
        }
        let id = a.artifact.as_ref().context("missing saved draft")?;
        let bytes = self.db.get(&v.project, id)?;
        let continuation = v.next_step(a).is_some();
        if !continuation && let Ok(change) = serde_json::from_slice::<ChangeSet>(&bytes) {
            ensure!(
                serde_json::to_vec(&change)? == bytes,
                "invalid prepared change"
            );
            change.validate(&v.spec, &t.id)?;
            change.validate_sources(tree).await?;
            return Ok(Work::Prepared(change));
        }
        let draft = DraftEdits::restore(tree, &t.id, t.round, &bytes).await?;
        ensure!(!continuation || !draft.is_empty(), "empty continuation");
        ensure!(serde_json::to_vec(&draft)? == bytes, "invalid staged draft");
        Ok(Work::Draft {
            edits: draft,
            changed: vec![],
        })
    }

    pub(crate) async fn recover_work<'a>(
        &self,
        v: &'a View,
        t: &Task,
        tree: &Tree,
    ) -> Result<Option<(&'a Attempt, Work)>> {
        if v.persistent(t) {
            let Some(old) = v.recovery(t) else {
                return Ok(None);
            };
            // Even a validly signed continuation may point to invalid bytes.
            // Falling through to a fresh attempt could lose edits or authors.
            let work = self.recover_attempt(v, t, tree, old).await?;
            return Ok(Some((old, work)));
        }
        // Older objectives have no signed choice of recovery point.
        let basis = digest(&v.spec);
        let mut previous = v
            .attempts
            .values()
            .filter(|a| {
                a.task == t.id
                    && a.epoch == v.epoch
                    && a.round == t.round
                    && (a.basis.is_empty() || a.basis == basis)
                    && a.artifact.is_some()
                    && (a.suspended || a.failure.is_some())
            })
            .collect::<Vec<_>>();
        previous.sort_by_key(|a| std::cmp::Reverse((a.updated, &a.id)));
        for a in previous {
            if let Ok(work) = self.recover_attempt(v, t, tree, a).await {
                return Ok(Some((a, work)));
            }
        }
        Ok(None)
    }
}
