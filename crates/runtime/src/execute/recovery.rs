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

/// Both the compact local editor and the general tool loop need to see
/// which draft they are editing. A failed publication never supplies a
/// previous turn's directions or a completed response.
pub(crate) fn draft_context(
    v: &View,
    task: &Task,
    old: &Attempt,
    changed: &[String],
    data: &mut Value,
) -> bool {
    let ci = v.ci_source(task);
    if ci.is_some_and(|source| source.attempt == old.id) {
        data["rejected_draft"] = json!(true);
        data["resumed"] = json!(
            "The source edits from the failed required CI run are staged. All checks and independent reviews must run again."
        );
        data["next_step"] = json!(
            "Inspect the staged files, reproduce the failure in isolation and correct the source. Resubmitting unchanged files with a new summary cannot fix CI."
        );
        return true;
    }
    let next = v.next_step(old);
    if let Some(step) = next {
        data["next_step"] = json!(step);
    }
    let moved = !old.basis.is_empty() && old.basis != digest(&v.spec);
    let correcting = v.correction(old).is_some();
    if correcting {
        data["rejected_draft"] = json!(true);
    }
    data["resumed"] = if moved {
        data["changed_inputs"] = json!(
            changed
                .iter()
                .take(4)
                .map(|p| p.chars().take(160).collect::<String>())
                .collect::<Vec<_>>()
        );
        let retry = if correcting {
            " The earlier proposal was rejected. Reassess its findings against the new sources."
        } else {
            ""
        };
        let skipped = changed.len();
        json!(format!(
            "A teammate integrated another change.{retry} Only edits against identical files were carried forward. {skipped} conflicting edits were left out. Inspect current sources including changed_inputs and finish the task against the new revisions. All checks and reviews must run again."
        ))
    } else if correcting {
        json!(
            "The rejected source edits are staged. Inspect them and address the previous findings. All checks and reviews will run again."
        )
    } else {
        json!("Previous edits are staged. Read the current content, finish the task and submit.")
    };
    ci.is_some()
        || (v.persistent(task)
            && (moved || correcting || next.is_some() || v.failed_attempts(task) > 0))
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
        claim: Option<&str>,
    ) -> Result<Option<(&'a Attempt, Work)>> {
        let current = self.recover_current(v, t, tree, claim).await?;
        if v.ci_source(t).is_none() || matches!(&current, Some((_, Work::Draft { .. }))) {
            return Ok(current);
        }
        let charter = self.db.charter(&v.project)?;
        let Some(source) = v.ci_draft(t, charter.current(), now()) else {
            return Ok(current);
        };
        let change = self.load_change(v, source)?;
        // Older workers could checkpoint the finished proposal just before
        // discovering it repeated the failed files. Never replay that as a
        // prepared submission, even if its summary and artifact ID changed.
        if let Some((_, Work::Prepared(proposal))) = &current
            && !same_outputs(proposal, &change)
        {
            return Ok(current);
        }
        let edits = DraftEdits::for_correction(tree, &t.id, t.round, &change).await?;
        Ok(Some((
            &v.attempts[&source.attempt],
            Work::Draft {
                edits,
                changed: Vec::new(),
            },
        )))
    }

    async fn recover_current<'a>(
        &self,
        v: &'a View,
        t: &Task,
        tree: &Tree,
        claim: Option<&str>,
    ) -> Result<Option<(&'a Attempt, Work)>> {
        if v.persistent(t) {
            let old = if let Some(required) = v.recovery(t) {
                required
            } else {
                // An offline writer may never have transferred the bytes.
                // This fallback is optional. A signed continuation above
                // must still wait for its exact inputs.
                let Some(prior) = claim
                    .and_then(|id| v.claim_drafts.get(id))
                    .filter(|source| {
                        source.task == t.id
                            && source.round == t.round
                            && source.epoch == v.epoch
                            && source.basis == digest(&v.spec)
                    })
                else {
                    return Ok(None);
                };
                let artifact = prior.artifact.as_ref().context("missing claim draft")?;
                if !self.db.object_ids(&v.project)?.contains(artifact) {
                    return Ok(None);
                }
                prior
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
                    && a.artifact != a.restored_draft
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
