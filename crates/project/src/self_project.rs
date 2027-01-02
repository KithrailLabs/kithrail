//! Checkout templates for the Kithrail source. The caller pins reviewed commits.
//! Loading one of these specifications does not select a source directory,
//! grant compute, import files, or authorize application updates.
use super::*;

const READ_ONLY: &str = include_str!("../../../examples/kithrail.json");
const PROPOSAL: &str = include_str!("../../../examples/kithrail-regression.json");
const OBJECTIVE: &str = include_str!("../../../examples/kithrail-regression.txt");
const WORKSPACE_RUNNER: &str = include_str!("self_project/check.py");
const PRIORITY_CONTRACT: &str = include_str!("self_project/priority_contract.rs");

/// Both development commands print a verification message on success.
/// A custom check can use the same name and print a measurement instead.
pub fn text_only_workspace_check(check: &Check) -> bool {
    let args = match check.argv.as_slice() {
        [args @ .., mode] if mode == "runtime" => args,
        args => args,
    };
    args.iter()
        .map(String::as_str)
        .eq(["python3", "-B", "-c", WORKSPACE_RUNNER, PRIORITY_CONTRACT])
}

pub fn kithrail_template(proposal: bool) -> Result<ProjectSpec> {
    let spec: ProjectSpec = serde_json::from_str(if proposal { PROPOSAL } else { READ_ONLY })?;
    spec.check()?;
    let [repo] = spec.repos.as_slice() else {
        anyhow::bail!("the Kithrail example needs exactly one source repository");
    };
    ensure!(
        !spec.publish
            && spec.allowed_providers == ["local".into()].into()
            && repo.name == "kithrail"
            && repo.remote == "KithrailLabs/kithrail"
            && repo.inputs.len() == 3
            && if proposal {
                repo.writable == ["crates/providers/tests/thread_budget.rs"]
            } else {
                repo.writable.is_empty()
            }
            && repo.inputs.iter().all(|path| {
                repo.writable.contains(path)
                    || spec
                        .protected_paths
                        .contains(&format!("{}/{path}", repo.name))
            })
            && repo.writable.iter().all(|path| repo.inputs.contains(path)),
        "expected a protected, local-only Kithrail example"
    );
    Ok(spec)
}

/// The suggestion is inert text. A new checkout can set its own name,
/// branch, revision and stricter model policy. Never infer a suggestion
/// from a project name or from a writable path alone.
pub fn suggested_objective(spec: &ProjectSpec) -> Option<&'static str> {
    static EXAMPLE: std::sync::OnceLock<Option<ProjectSpec>> = std::sync::OnceLock::new();
    let expected = EXAMPLE.get_or_init(|| kithrail_template(true).ok());
    let mut exercise = expected.as_ref()?.clone();
    let [repo] = spec.repos.as_slice() else {
        return None;
    };
    exercise.repos[0].revision.clone_from(&repo.revision);
    exercise.repos[0].branch.clone_from(&repo.branch);
    exercise.name.clone_from(&spec.name);
    exercise
        .allowed_model_licenses
        .clone_from(&spec.allowed_model_licenses);
    exercise
        .allowed_providers
        .clone_from(&spec.allowed_providers);
    (exercise == *spec && spec.require_pinned().is_ok()).then(|| OBJECTIVE.trim())
}

/// A daily workspace for improving scheduling, retrieval and representation.
/// The verifier is embedded in the signed scope. A patch cannot edit the
/// running verifier, grant itself more inputs or replace the installation.
pub(crate) fn development() -> Result<ProjectSpec> {
    let mut spec: ProjectSpec =
        serde_json::from_str(include_str!("../../../examples/kithrail-scheduler.json"))?;
    spec.name = "Kithrail development".into();
    spec.vision = "Help people turn requests and public issues into verified work. Improve fair allocation, repository search and symbol selection, editing context, avatar rendering and regression coverage. Preserve authority boundaries and test existing behavior. Cover changes with a focused regression test. The installed application changes through a separate upgrade.".into();
    let repo = &mut spec.repos[0];
    repo.inputs.extend(
        [
            "crates/avatar",
            "crates/project",
            "crates/protocol",
            "crates/windows",
            "crates/providers/src/threads.rs",
            "examples",
            "scripts/check_threads.rs",
        ]
        .map(str::to_string),
    );
    repo.writable = [
        "crates/scheduler/src/priority.rs",
        "crates/scheduler/src/focus.rs",
        "crates/scheduler/src/lib.rs",
        "crates/scheduler/tests",
        "crates/project/src/context.rs",
        "crates/project/src/symbols.rs",
        "crates/project/src/targets.rs",
        "crates/project/src/window.rs",
        "crates/project/tests",
        "crates/avatar/src/lib.rs",
        "crates/avatar/tests",
    ]
    .map(str::to_string)
    .to_vec();
    spec.protected_paths = [
        "Cargo.toml",
        "Cargo.lock",
        "crates/core",
        "crates/protocol",
        "crates/windows",
        "crates/providers",
        "scripts",
        "examples",
        "crates/avatar/Cargo.toml",
        "crates/project/Cargo.toml",
        "crates/project/src/self_project",
        "crates/project/tests/snapshot.rs",
        "crates/project/tests/props.rs",
        "crates/scheduler/Cargo.toml",
        "crates/scheduler/src/tests",
    ]
    .map(|s| format!("kithrail/{s}"))
    .to_vec();
    spec.cargo_roots.insert(
        "kithrail/Cargo.lock".into(),
        ["kithrail-scheduler", "kithrail-project", "kithrail-avatar"]
            .map(str::to_string)
            .to_vec(),
    );
    spec.min_disk_mib = 2048;
    spec.guest_requirements.memory_mib = 2048;
    spec.guest_requirements.transfer_mib = 192;
    spec.guest_requirements.seconds = 1200;
    let argv = &mut spec.checks[0].argv;
    argv[3] = WORKSPACE_RUNNER.into();
    // Pin the acceptance test to this installation, independently of the checkout.
    argv.push(PRIORITY_CONTRACT.into());
    Ok(spec)
}

/// Opt-in, larger environment for changes to the application's orchestration.
/// Reach the real runtime through its locked Linux dependency graph. Never
/// expose writable credentials, isolation, policy, ledger or publisher code.
pub(crate) fn runtime() -> Result<ProjectSpec> {
    let mut spec = development()?;
    spec.name = "Kithrail runtime".into();
    spec.vision="Improve how Kithrail breaks down requests, allocates agents, retrieves context, helps stalled workers and explains team progress. Keep permissions, isolated execution, review thresholds and usage limits intact. Cover behavior with regression tests. Changes go through separate human-controlled application upgrades.".into();
    let repo = &mut spec.repos[0];
    repo.inputs
        .retain(|s| s != "crates/providers/src/threads.rs");
    repo.inputs.extend(
        [
            "crates/identity",
            "crates/fleet",
            "crates/claude-code",
            "crates/inference",
            "crates/isolation",
            "crates/providers",
            "crates/publisher",
            "crates/store",
            "crates/supervision",
            "crates/sync",
            "crates/runtime",
            "scripts/guest-loopback-test.py",
            "scripts/guest-approach.gd",
            "scripts/guest-clock.gd",
            "scripts/guest-entry.gd",
            "packaging/licenses",
        ]
        .map(str::to_string),
    );
    repo.writable.extend(
        [
            "crates/runtime/src/prompts/outline.rs",
            "crates/runtime/src/prompts/parallel.rs",
            "crates/runtime/src/prompts/document.rs",
            "crates/runtime/src/prompts/portrait.rs",
            "crates/runtime/src/dashboard/coverage.rs",
            "crates/runtime/src/focus.rs",
            "crates/runtime/src/coordination.rs",
            "crates/runtime/src/workflow.rs",
            "crates/runtime/tests",
        ]
        .map(str::to_string),
    );
    spec.protected_paths.extend(
        [
            "crates/identity",
            "crates/fleet",
            "crates/claude-code",
            "crates/inference",
            "crates/isolation",
            "crates/publisher",
            "crates/store",
            "crates/supervision",
            "crates/sync",
            "crates/runtime/Cargo.toml",
            "crates/runtime/src/tests",
            "crates/runtime/src/tests.rs",
            "packaging/licenses",
        ]
        .map(|s| format!("kithrail/{s}")),
    );
    spec.cargo_roots.insert(
        "kithrail/Cargo.lock".into(),
        vec!["kithrail-runtime".into()],
    );
    // The frozen registry and build outputs coexist with profiles opened
    // by the tests. Leave the daemon's normal 2 GiB free-space reserve.
    spec.min_disk_mib = 6144;
    spec.guest_requirements.memory_mib = 3072;
    spec.guest_requirements.transfer_mib = 512;
    spec.guest_requirements.seconds = 2400;
    spec.toolchains
        .insert("openssl-static".into(), "3.5".into());
    spec.checks[0].argv.push("runtime".into());
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_prompt_only_applies_to_its_original_scope() -> Result<()> {
        let baseline = kithrail_template(false)?;
        let mut spec = kithrail_template(true)?;
        assert_eq!(baseline.repos[0].revision, spec.repos[0].revision);
        assert!(suggested_objective(&baseline).is_none());
        assert!(suggested_objective(&spec).is_none());
        spec.repos[0].revision = "b".repeat(40);
        let goal = suggested_objective(&spec).unwrap();
        assert!(goal.starts_with(&format!("Create {}.", spec.repos[0].writable[0])));
        let file = EditWindow::new_file(&spec.repos[0].writable[0], goal, 1024).unwrap();
        assert_eq!(file.function(), Some("odd_thread_budget"));
        assert!(!file.original().contains("assert_eq!"));
        spec.checks[0].argv.push("different".into());
        assert!(suggested_objective(&spec).is_none());
        spec.checks[0].argv.pop();
        spec.repos[0].inputs.push("extra".into());
        assert!(suggested_objective(&spec).is_none());
        Ok(())
    }
}
