//! Validate the structure of explicitly requested parallel work independently
//! of the provider's choice of titles and keys.
use super::*;

#[derive(PartialEq, Eq)]
pub(super) enum Layout {
    Unspecified,
    Independent,
    Combined,
}

pub(super) fn layout(title: &str) -> Layout {
    let lower = title.to_lowercase();
    let parallel = lower.split(['.', ';', '\n']).any(|s| {
        [
            "independent sections",
            "independent tasks",
            "independent deliverables",
            "independent parts",
            "parallel tasks",
            "parallel deliverables",
            "work in parallel",
            "develop in parallel",
            "run in parallel",
            "can proceed in parallel",
            "are independent of each other",
        ]
        .iter()
        .any(|m| s.contains(m))
            && !s.split_whitespace().any(|word| {
                matches!(
                    word,
                    "without" | "except" | "skip" | "never" | "not" | "don't" | "no"
                )
            })
    });
    if !parallel {
        return Layout::Unspecified;
    }
    let merge = [
        "use both",
        "combine both",
        "using both",
        "requires both",
        "combine the",
        "integrate the",
        "use all",
        "using all",
        "combined result",
        "combined guide",
        "final integration",
    ]
    .iter()
    .any(|m| lower.contains(m));
    if merge {
        Layout::Combined
    } else {
        Layout::Independent
    }
}

/// One bit per earlier task in the signed plan. Combine the already checked
/// predecessors of each dependency without enumerating paths through the DAG.
pub(super) fn ancestors(tasks: &[Work]) -> Result<Vec<u128>> {
    const _: () = assert!(MAX_PLAN_TASKS <= u128::BITS as usize);
    ensure!(
        (1..=MAX_PLAN_TASKS).contains(&tasks.len()),
        "invalid plan size"
    );
    let mut closure = std::collections::BTreeMap::<&str, u128>::new();
    let mut ancestors = Vec::with_capacity(tasks.len());
    for (i, task) in tasks.iter().enumerate() {
        let mut preceding = 0;
        for dep in &task.depends {
            preceding |= *closure
                .get(dep.as_str())
                .context("list each prerequisite before its dependents")?;
        }
        ancestors.push(preceding);
        ensure!(
            closure
                .insert(&task.key, preceding | (1u128 << i))
                .is_none(),
            "duplicate task key"
        );
    }
    Ok(ancestors)
}

pub(super) fn check(title: &str, tasks: &[Work]) -> Result<()> {
    let requested = layout(title);
    if requested == Layout::Unspecified {
        return Ok(());
    }
    let before = ancestors(tasks)?;
    // A redundant edge in an otherwise serial chain is not parallel work.
    ensure!(
        before
            .iter()
            .enumerate()
            .any(|(i, mask)| (mask.count_ones() as usize) < i),
        "give independent deliverables separate parallel tasks"
    );
    // A join of only two branches cannot stand in for a combined result
    // if another branch can still finish after the purported integration.
    ensure!(
        requested != Layout::Combined
            || before
                .last()
                .is_some_and(|mask| mask.count_ones() as usize + 1 == tasks.len()),
        "make the integration task depend on each independent deliverable"
    );
    Ok(())
}
