use anyhow::{Context, Result, ensure};
use kithrail_core::{Check, ProjectSpec, Repository};
use kithrail_isolation::{Config, Limits, Session};
use kithrail_project::{Roots, Tree};
use std::{fs, process::Command};
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "requires the VM helper and a guest with protected input monitoring"]
async fn a_successful_command_cannot_replace_a_protected_test_and_restore_it() -> Result<()> {
    let root = tempfile::tempdir()?;
    let repo = root.path().join("fixture");
    fs::create_dir_all(repo.join("checks"))?;
    fs::create_dir_all(repo.join("bulk"))?;
    let git = |args: &[&str]| -> Result<String> {
        let output = Command::new("/usr/bin/git")
            .env_clear()
            .env("HOME", root.path())
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&repo)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args)
            .output()?;
        ensure!(output.status.success(), "failed to prepare fixture");
        Ok(String::from_utf8(output.stdout)?.trim().into())
    };
    git(&["init", "-qb", "main"])?;
    let file = repo.join("checks/verify line");
    fs::write(&file, b"original")?;
    for i in 0..512 {
        fs::write(repo.join(format!("bulk/item{i}")), b"unused")?;
    }
    git(&["add", "."])?;
    git(&["commit", "-qm", "Pinned checks"])?;
    fs::write(&file, b"unsaved change")?;
    let mut spec = ProjectSpec::observe("Watch checks", "Preserve the exact test procedure");
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "local/demo".into(),
        branch: "main".into(),
        revision: git(&["rev-parse", "HEAD"])?,
        inputs: vec!["checks".into()],
        writable: vec!["checks".into()],
        excluded: vec![],
        generated: vec![],
    });
    spec.protected_paths = vec!["demo/checks/verify line".into()];
    for (name, script) in [
        (
            "ordinary",
            r#"test "$(cat 'checks/verify line')" = original; printf ok > artifact"#,
        ),
        (
            "misleading",
            r#"printf disabled > 'checks/verify line'; printf original > 'checks/verify line'; echo success"#,
        ),
        ("later", "echo success"),
    ] {
        spec.checks.push(Check {
            name: name.into(),
            repo: "demo".into(),
            visual: false,
            capture_after_stdout: None,
            expected_stdout: None,
            argv: vec!["sh".into(), "-ec".into(), script.into()],
        });
    }
    let roots = Roots::from([("demo".into(), repo.clone())]);
    let config = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: root.path().into(),
        diagnostics: std::env::var_os("KITHRAIL_VM_LOG").is_some(),
        limits: Limits {
            cores: 1,
            memory_mib: 512,
            seconds: 90,
            ..Default::default()
        },
    };
    for layered in [false, true] {
        if layered {
            spec.repos[0].inputs.push("bulk".into());
            spec.protected_paths = vec!["checks".into()];
        }
        config.require_compatible(&spec)?;
        let tree = Tree::open(&spec, &roots, 4096).await?;
        let mut vm = Session::for_tree(&config, CancellationToken::new(), &tree).await?;
        assert!(vm.check_report(&spec, "test", 0).await.is_err());
        vm.materialize(&tree).await?;
        assert_eq!(vm.source_stats().is_some(), layered);
        if layered {
            assert_eq!(vm.source_stats(), Some((1, 8)));
        }
        let reports = vm.reports(&spec, "test").await?;
        assert_eq!(reports.len(), 3);
        reports[0].verify(&spec, "test")?;
        assert_eq!(reports[0].version, 2);
        assert_eq!(vm.read("demo/checks/verify line", 16).await?, b"original");
        for report in &reports[1..] {
            assert!(report.verify(&spec, "test").is_err());
            assert_eq!(report.status, 125, "{report:?}");
            assert!(report.stdout.is_empty());
            assert!(report.stderr.contains("protected input"), "{report:?}");
        }
        println!("Layered={layered} · {}", reports[1].stderr);
        vm.finish().await?;
    }
    assert_eq!(fs::read(file)?, b"unsaved change");
    assert!(!repo.join("artifact").exists());
    Ok(())
}
