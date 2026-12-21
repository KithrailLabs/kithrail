//! Read-only rehearsal with the actual exporter and both pinned repositories.
//! A valid receiving snapshot can still be behind the current shared sources.
mod support;
use anyhow::{Context, Result, ensure};
use kithrail_core::ProjectSpec;
use kithrail_isolation::{Config, Limits, Session};
use kithrail_project::{Roots, Tree};
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

fn inspection() -> Result<ProjectSpec> {
    let spec: ProjectSpec =
        serde_json::from_str(include_str!("../../../examples/game-exports.json"))?;
    spec.check()?;
    Ok(spec)
}

#[test]
fn observation_cannot_edit_or_publish_and_uses_the_pilot_pins() -> Result<()> {
    let spec = inspection()?;
    let pilot: ProjectSpec =
        serde_json::from_str(include_str!("../../../examples/game-pilot.json"))?;
    pilot.check()?;
    assert_eq!(spec.revisions(), pilot.revisions());
    for template in [&spec, &pilot] {
        assert!(!template.publish);
        assert_eq!(template.allowed_providers, ["local".to_owned()].into());
        assert!(
            template
                .repos
                .iter()
                .all(|repo| repo.remote == format!("local/{}", repo.name))
        );
    }
    // The receiver manifest alone gave a false impression of freshness
    // on this fixture. Reuse the exact source checks in the full pilot.
    assert_eq!(pilot.checks[1].name, "export");
    assert_eq!(pilot.checks[1].repo, spec.checks[0].repo);
    assert_eq!(pilot.checks[1].argv, spec.checks[0].argv);
    assert_eq!(pilot.checks[2..4], spec.checks[1..]);
    assert!(
        pilot
            .protected_paths
            .contains(&"game.shared/viewer/rust/export".into())
    );
    assert!(pilot.guest_requirements.transfer_mib >= 65536);
    assert!(pilot.guest_requirements.memory_mib >= spec.guest_requirements.memory_mib);
    assert!(pilot.guest_requirements.seconds >= spec.guest_requirements.seconds);
    assert_eq!(spec.git_metadata, pilot.git_metadata);
    assert!(spec.tools.is_empty() && !spec.publish && spec.architecture.is_empty());
    assert!(
        spec.repos
            .iter()
            .all(|r| r.writable.is_empty() && r.generated.is_empty())
    );
    assert_eq!(spec.allowed_providers, ["local".to_owned()].into());
    assert!(
        spec.toolchains
            .iter()
            .all(|(k, v)| pilot.toolchains.get(k) == Some(v))
    );
    assert_eq!(spec.checks.len(), 3);
    assert!(spec.checks[1].argv.last().unwrap().contains("plan_export"));
    assert!(
        spec.checks[2]
            .argv
            .last()
            .unwrap()
            .contains("validate_export")
    );
    Ok(())
}

#[test]
fn binding_selection_rejects_ambiguous_or_nested_modules() -> Result<()> {
    let sample =
        |members: &str| support::binding_name(&format!("[workspace]\nmembers = [{members}]\n"));
    assert_eq!(sample("'sample-core', 'sample-godot'")?, "sample-godot");
    for bad in [
        "'other'",
        "'../escape-godot'",
        "'x-godot', 'y-godot'",
        "'A B-godot'",
        "'-godot'",
    ] {
        assert!(sample(bad).is_err(), "{bad}");
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires both pinned game trees and a trusted guest with --studio-registry or --pilot"]
async fn compare_pinned_studio_sources() -> Result<()> {
    let root = tempfile::tempdir()?;
    let spec = kithrail_project::Preset::GameExports.reviewed_pilot()?;
    let repos = PathBuf::from(std::env::var("KITHRAIL_PILOT")?).canonicalize()?;
    let roots = spec
        .repos
        .iter()
        .map(|r| (r.name.clone(), repos.join(&r.name)))
        .collect::<Roots>();
    let binding = support::binding(&spec.repos[0], &roots).await?;
    let cfg = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 2,
            memory_mib: 2048,
            disk_mib: 1536,
            seconds: 2700,
            transfer_mib: 32768,
            ..Limits::default()
        },
    };
    cfg.require_compatible(&spec)?;
    let tree = Tree::open(&spec, &roots, 24 * 1024 * 1048576u64).await?;
    println!(
        "Inspecting {} pinned inputs ({} bytes)",
        tree.files.len(),
        tree.total
    );
    let mut session = Session::for_tree(&cfg, CancellationToken::new(), &tree).await?;
    session.materialize(&tree).await?;
    let digest = kithrail_core::digest(&spec);
    let start = std::time::Instant::now();
    let mut reports = Vec::new();
    for (index, check) in spec.checks.iter().enumerate() {
        println!("Checking {}", check.name);
        let r = session.check_report(&spec, &digest, index).await?;
        println!(
            "{} exited {} after {:?}, transfers {:?}\n{}\n{}",
            r.check,
            r.status,
            start.elapsed(),
            session.source_stats(),
            r.stdout,
            r.stderr
        );
        assert!(!r.truncated, "need the complete Studio report");
        reports.push(r);
    }
    session.finish().await?;
    let [receiver, plan, sources] = reports.as_slice() else {
        anyhow::bail!("Expected all three Studio results")
    };
    receiver.verify(&spec, &digest)?;
    plan.verify(&spec, &digest)?;
    assert!(
        receiver
            .stdout
            .contains("Verified 2179 shared export records.")
    );
    let mut actions = plan.stdout.lines();
    assert_eq!(
        actions.next(),
        Some("Studio shared code plan · 258 outputs · 0 conflicts")
    );
    let changes: Vec<_> = actions.collect();
    assert_eq!(changes.len(), 8, "unexpected Studio plan: {changes:?}");
    for path in ["hair_preview/f4m4.rs", "hair_preview/f4m4_fit.json"] {
        let file = format!("rust/shared/{binding}/src/character/{path}");
        assert!(
            changes.contains(&format!("create  {file}").as_str()),
            "{file}"
        );
    }
    // This fixture includes known differences. Never convert those into a
    // passing project check. The test passes only if the evidence rejects it.
    ensure!(
        sources.status != 0 && sources.verify(&spec, &digest).is_err(),
        "the pinned export validation should be blocked"
    );
    // The dashboard keeps the last 4 KiB of the check log. The totals
    // must remain readable after the full list of individual outputs.
    let footer = sources.stdout.trim_end();
    assert!(footer.ends_with(concat!(
        "Studio validation · 2181 outputs · 0 collection errors\n",
        "1213  exported\n",
        "2  missing_dependency\n",
        "909  modified_source\n",
        "57  stale_preparation"
    )));
    for path in ["hair_preview/f4m4.rs", "hair_preview/f4m4_fit.json"] {
        let missing = format!("missing_dependency  rust/shared/{binding}/src/character/{path}");
        assert!(sources.stdout.lines().any(|line| line == missing), "{path}");
    }
    for path in [
        "animation.rs",
        "hair_preview/body.rs",
        "hair_preview/contact.rs",
        "hair_preview/mod.rs",
        "hair_preview/mount.rs",
        "import.rs",
    ] {
        let file = format!("rust/shared/{binding}/src/character/{path}");
        assert!(
            changes.contains(&format!("update  {file}").as_str()),
            "{file}"
        );
        assert!(
            sources
                .stdout
                .lines()
                .any(|line| line == format!("modified_source  {file}")),
            "{file}"
        );
    }
    Ok(())
}
