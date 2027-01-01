//! Carry independent, already approved routine edits to a newer commit.
//! Never apply a context patch, merge conflicting lines or reuse a verdict.
use super::*;

fn retarget(bytes: &[u8], task: &str, from: &ProjectSpec, to: &ProjectSpec) -> Result<ChangeSet> {
    let mut cs: ChangeSet = serde_json::from_slice(bytes)?;
    ensure!(
        serde_json::to_vec(&cs)? == bytes,
        "noncanonical previous candidate"
    );
    cs.validate(from, task)?;
    ensure!(
        !cs.changes.is_empty()
            && cs.changes.iter().all(|change| change.producer.is_none())
            && from.tools.is_empty(),
        "generated outputs require a fresh authoring pass"
    );
    let mut advanced = from.clone();
    for r in &mut advanced.repos {
        r.revision = to
            .repos
            .iter()
            .find(|n| n.name == r.name)
            .context("repository removed")?
            .revision
            .clone();
    }
    ensure!(
        digest(&advanced) == digest(to) && cs.spec != digest(to),
        "project permissions changed or base did not move"
    );
    cs.spec = digest(to);
    cs.bases = to.revisions();
    cs.validate(to, task)?;
    Ok(cs)
}

pub(super) async fn prior(
    db: &Store,
    v: &View,
    t: &Task,
    tree: &Tree,
    agent: &str,
) -> Option<(Id, ChangeSet)> {
    if v.publication_order.is_empty()
        || t.work.risk != Risk::Routine
        || v.spec.repos.is_empty()
        || !v.spec.tools.is_empty()
    {
        return None;
    }
    let target = digest(&v.spec);
    let candidates: Vec<_> = v
        .candidates
        .values()
        .filter(|c| c.task == t.id && c.round == t.round && c.epoch == v.epoch)
        .collect();
    // A failure on the new inputs must return to a model for correction.
    if candidates.iter().any(|c| c.spec == target) {
        return None;
    }
    let mut eligible = candidates
        .into_iter()
        .filter_map(|c| {
            let (_, base) = v.rebase_source(&c.id, t, agent, &target).ok()?;
            let position = v
                .publication_order
                .iter()
                .rposition(|id| v.candidates[id].spec == c.spec)?;
            let weight = c
                .reviews
                .values()
                .filter(|vote| vote.approve)
                .map(|vote| vote.weight)
                .sum::<u32>();
            Some((position, weight, c, base))
        })
        .collect::<Vec<_>>();
    eligible.sort_by_key(|(index, weight, c, _)| (std::cmp::Reverse((*index, *weight)), &c.id));
    for (_, _, old, base) in eligible.into_iter().take(4) {
        let Ok(bytes) = db.get(&v.project, &old.artifact) else {
            continue;
        };
        let Ok(cs) = retarget(&bytes, &t.id, &base, &v.spec) else {
            continue;
        };
        if cs.repositories() == old.changes && cs.validate_sources(tree).await.is_ok() {
            return Some((old.id.clone(), cs));
        }
    }
    None
}

pub(super) fn verify(db: &Store, v: &View, c: &Candidate, cs: &ChangeSet) -> Result<()> {
    if let Some(source) = &c.rebased_from {
        // Only the exact failed publication can use the previous round.
        // Its source is compared byte for byte by the same checks below.
        let task = &v.tasks[&c.task];
        let (previous, base) = if v.ci_source(task).is_some_and(|old| old.id == c.id) {
            v.ci_rebase_origin(c, db.charter(&v.project)?.current(), now())?
        } else {
            v.rebase_source(source, task, &v.attempts[&c.attempt].agent, &c.spec)?
        };
        let original = db.get(&v.project, &previous.artifact)?;
        ensure!(
            previous.authors.is_subset(&c.authors)
                && retarget(&original, &c.task, &base, &v.spec)? == *cs,
            "rebased candidate differs from its signed original"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_project::{Edit, example};
    #[tokio::test]
    async fn new_base_must_preserve_every_original_input_and_mode() -> Result<()> {
        let (spec, _, mut data) = example()?;
        let manifest = serde_json::from_slice(&data.pop().unwrap())?;
        let mut tree = Tree::restore(
            &spec,
            manifest,
            Arc::new(move |_| Ok(data[0].clone())),
            65536,
        )?;
        let task = "o/1/boarding";
        let cs = ChangeSet::create(
            &tree,
            task,
            Proposal {
                summary: "Require a free seat for boarding".into(),
                edits: vec![Edit {
                    repo: "demo".into(),
                    path: "boarding.py".into(),
                    content: "def allowed(seats): return seats > 0\n".into(),
                    remove: false,
                }],
            },
        )?;
        let raw = serde_json::to_vec(&cs)?;
        assert!(retarget(&raw, task, &spec, &spec).is_err());
        tree.spec.repos[0].revision = "a".repeat(40);
        let updated = retarget(&raw, task, &spec, &tree.spec)?;
        updated.validate_sources(&tree).await?;
        assert_ne!(updated.bases, cs.bases);
        assert_eq!(updated.changes, cs.changes);
        let key = "demo/boarding.py";
        tree.files.get_mut(key).unwrap().executable = true;
        assert!(updated.validate_sources(&tree).await.is_err());
        let file = tree.files.get_mut(key).unwrap();
        file.executable = false;
        file.oid = "c".repeat(40);
        assert!(updated.validate_sources(&tree).await.is_err());
        tree.files.remove(key);
        assert!(updated.validate_sources(&tree).await.is_err());
        tree.spec.vision.push_str(" Additional instructions.");
        assert!(retarget(&raw, task, &spec, &tree.spec).is_err());
        Ok(())
    }
}
