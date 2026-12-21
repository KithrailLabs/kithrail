use anyhow::{Context, Result};
use kithrail_isolation::{Config, Limits, Session};
use kithrail_project::{
    ChangeSet, Edit, Proposal, Roots, Tree, kithrail_template, suggested_objective,
};
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "requires local Kithrail Git history and an isolated guest with Rust"]
async fn self_project_detects_omitted_immediate_assertion() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: dir.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 2,
            memory_mib: 1024,
            seconds: 180,
            ..Limits::default()
        },
    };
    let mut spec = kithrail_template(true)?;
    let path = spec.repos[0].writable[0].clone();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    spec.repos[0].revision = kithrail_project::inspect(&root).await?.revision;
    let tree = Tree::open(
        &spec,
        &Roots::from([("kithrail".into(), root)]),
        1024 * 1024,
    )
    .await?;
    assert_eq!(tree.files.len(), 2);
    let objective = suggested_objective(&spec).unwrap();
    assert_eq!(
        tree.named_creation(objective),
        Some(("kithrail", path.as_str()))
    );
    let before = objective
        .split_once("```rust\n")
        .unwrap()
        .1
        .strip_suffix("}\n```")
        .unwrap();
    let boundaries = "    assert_eq!(budget.current(5, now + Duration::from_secs(299)), 3);\n    assert_eq!(budget.current(5, now + Duration::from_secs(300)), 5);\n";
    // The first version passes every check in the initial repository's
    // harness but misses one of the objective's three time points.
    for immediate in [false, true] {
        let start = if immediate {
            "    assert_eq!(budget.current(5, now), 3);\n"
        } else {
            ""
        };
        let edit = Edit {
            repo: "kithrail".into(),
            path: path.clone(),
            content: format!("{before}{start}{boundaries}}}\n"),
            remove: false,
        };
        let task = "budget-check";
        let change = ChangeSet::create(
            &tree,
            task,
            Proposal {
                summary: "Test the thread limit after interruption and near its expiry".into(),
                edits: vec![edit],
            },
        )?;
        let mut vm = Session::for_tree(&config, CancellationToken::new(), &tree).await?;
        vm.materialize(&tree).await?;
        vm.apply(&tree, task, &change).await?;
        let artifact = kithrail_core::digest(&change);
        let reports = vm.reports(&spec, &artifact).await?;
        vm.finish().await?;
        let [report] = reports.as_slice() else {
            anyhow::bail!("missing test receipt")
        };
        println!(
            "immediate={immediate} status={} stdout={} stderr={}",
            report.status, report.stdout, report.stderr
        );
        assert_eq!(report.verify(&spec, &artifact).is_ok(), immediate);
        assert_eq!(
            report.stdout.matches("Detected ").count(),
            if immediate { 4 } else { 3 }
        );
        if !immediate {
            assert!(
                report
                    .failure_excerpt(&spec, &artifact)
                    .unwrap()
                    .contains("immediate reduction")
            );
        }
        assert!(dir.path().read_dir()?.next().is_none());
    }
    Ok(())
}
