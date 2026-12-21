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

pub(super) fn check(title: &str, tasks: &[Work]) -> Result<()> {
    let requested = layout(title);
    if requested == Layout::Unspecified {
        return Ok(());
    }
    let mut ancestors = Map::<BTreeSet<String>>::new();
    let mut separate = false;
    let mut joined = false;
    for task in tasks {
        let mut preceding = BTreeSet::new();
        for dep in &task.depends {
            let prev = ancestors
                .get(dep)
                .context("list each prerequisite before its dependents")?;
            preceding.insert(dep.clone());
            preceding.extend(prev.iter().cloned());
            // A serial chain with one redundant dependency isn't a fan-in.
            if task.depends.iter().any(|other| {
                other != dep
                    && !prev.contains(other)
                    && ancestors.get(other).is_some_and(|s| !s.contains(dep))
            }) {
                joined = true;
            }
        }
        if preceding.len() < ancestors.len() {
            separate = true;
        }
        ancestors.insert(task.key.clone(), preceding);
    }
    ensure!(
        separate,
        "give independent deliverables separate parallel tasks"
    );
    ensure!(
        requested != Layout::Combined || joined,
        "make the integration task depend on each independent deliverable"
    );
    Ok(())
}
