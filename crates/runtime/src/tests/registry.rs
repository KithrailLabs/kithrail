use super::*;

// Exercise the installed guest fixture against the real public API in ordinary CI.
mod priority_contract {
    include!("../../../project/src/self_project/priority_contract.rs");
}

fn scheduler() -> Result<ProjectSpec> {
    let mut spec: ProjectSpec =
        serde_json::from_str(include_str!("../../../../examples/kithrail-scheduler.json"))?;
    assert!(spec.require_pinned().is_err());
    spec.repos[0].revision = "c".repeat(40);
    spec.require_pinned()?;
    Ok(spec)
}

#[tokio::test]
async fn selected_workspace_packages_block_checks_until_prepared_on_this_node() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), dir.path().into(), None)?;
    let spec = scheduler()?;
    let project = db.create(spec.clone())?;
    let v = db.view(&project)?;
    let mut assignment = Assignment::new(spec);
    assignment
        .roots
        .insert("kithrail".into(), dir.path().to_owned());
    rt.configure(Settings {
        projects: Map::from([(project.clone(), assignment)]),
        ..Default::default()
    })?;
    let detail = rt.cargo_problem(&v)?.unwrap();
    assert!(detail.contains("Prepare Rust dependencies"));
    assert_eq!(rt.dashboard(Some(&project))?["cargo_problem"], detail);
    assert_eq!(rt.start_baseline(&v).unwrap_err().to_string(), detail);
    assert!(rt.state.lock().jobs.is_empty());
    let other = db.create(ProjectSpec::observe("Draft", "Write a proposal"))?;
    assert!(rt.cargo_problem(&db.view(&other)?)?.is_none());
    Ok(())
}

#[tokio::test]
async fn stale_registry_suspends_before_boot_and_recovers_without_a_download() -> Result<()> {
    for required in [true, false] {
        stale_registry(required).await?;
    }
    Ok(())
}

async fn stale_registry(required: bool) -> Result<()> {
    use std::fs;
    use workflow::setup::Hold;

    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source");
    fs::create_dir(&source)?;
    git(&source, &["init", "-qb", "main"])?;
    fs::write(
        source.join("boarding.py"),
        "def board(seats): return True\n",
    )?;
    fs::write(
        source.join("check_boarding.py"),
        "from boarding import board\nassert not board(0)\n",
    )?;
    // One locally cached fixture. Both registry approvals have zero download allowance.
    let checksum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let lock = format!(
        r#"version = 4
[[package]]
name = "demo"
version = "0.1.0"
dependencies = ["route"]
[[package]]
name = "route"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{checksum}"
"#
    );
    let commit = || -> Result<Id> {
        git(&source, &["add", "."])?;
        git(&source, &["commit", "-qm", "Pinned project"])?;
        git(&source, &["rev-parse", "HEAD"])
    };
    fs::write(source.join("Cargo.lock"), &lock)?;
    let mut spec = kithrail_project::example()?.0;
    spec.repos[0].revision = commit()?;
    spec.repos[0].inputs.push("Cargo.lock".into());
    spec.dependencies.push("demo/Cargo.lock".into());
    if required {
        spec.cargo_roots
            .insert("demo/Cargo.lock".into(), vec!["demo".into()]);
    }
    let db = Store::open(dir.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), dir.path().into(), None)?;
    let p = db.create(spec.clone())?;
    let other = db.create(project())?;
    let binding = local(&p, &["implement"]);
    let configure = |spec: &ProjectSpec| {
        let mut a = Assignment::new(spec.clone());
        a.roots.insert("demo".into(), source.clone());
        rt.configure(Settings {
            contribution: enabled(),
            projects: Map::from([(p.clone(), a), (other.clone(), Assignment::new(project()))]),
            bindings: Map::from([("local".into(), binding.clone())]),
            ..Default::default()
        })
    };
    configure(&spec)?;
    let index = json!({"name":"route","vers":"1.0.0","cksum":checksum,"yanked":false,"deps":[],"features":{}});
    db.cache_package(checksum, &serde_json::to_vec(&index)?, b"abc")?;
    let original = db.view(&p)?;
    let locks = &spec.dependencies;
    let plan = rt.inspect_cargo(&original, locks).await?;
    let old = plan["id"].as_str().unwrap();
    assert_eq!(
        rt.prepare_cargo(&original, locks, old, 0).await?["downloaded"],
        0
    );

    // The checkout moves ahead. The old pinned tree is still usable even
    // with a different lockfile in HEAD. Only repinning changes eligibility.
    fs::write(source.join("Cargo.lock"), format!("{lock}# new lock\n"))?;
    let mut updated = spec.clone();
    updated.repos[0].revision = commit()?;
    rt.preflight_cargo(&original, &rt.tree(&original).await?)?;
    db.append(
        &p,
        Action::Project {
            previous: Some(digest(&spec)),
            spec: Box::new(updated.clone()),
        },
    )?;
    configure(&updated)?;
    fs::write(source.join("Cargo.lock"), &lock)?;
    rt.state.lock().health = volunteers::reading(600);
    let agent = persistence::profile(&db, &p, &binding)?;
    db.append(
        &p,
        Action::Objective {
            id: "route".into(),
            title: "Check the boarding station".into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    let task = persistence::plan(&db, &p, "route", false)?;
    let v = db.view(&p)?;
    let job = Job {
        key: format!("{p}/work/{task}"),
        project: p.clone(),
        task: Some(task.clone()),
        agent: Some(agent),
        start: now(),
        spec: digest(&v.spec),
        epoch: v.epoch,
        op: Operation::Implement {
            attempt: "stale".into(),
            score: 100_000,
        },
        provider: Some(Arc::new(Scripted {
            binding,
            name: "Fixture Worker".into(),
        })),
        token: CancellationToken::new(),
    };
    // No VM is configured. The coordinator must identify the exact setup
    // hold before attempting to boot one or calling the provider.
    let error = rt.perform(&job).await.unwrap_err();
    assert_eq!(
        error.downcast_ref::<Hold>(),
        Some(&Hold::CargoStale),
        "{error:?}"
    );
    rt.interrupted(&job, "stale", &error, false);
    let v = db.view(&p)?;
    assert!(v.attempts["stale"].suspended);
    assert_eq!(v.attempts_used(&v.tasks[&task]), 0);
    assert_eq!(
        rt.dashboard(Some(&p))?["cargo_problem"],
        Hold::CargoStale.message()
    );
    assert!(rt.cargo_problem(&db.view(&other)?)?.is_none());
    assert!(rt.cargo_problem(&original)?.is_none());
    assert!(rt.prepare_cargo(&v, locks, old, 0).await.is_err());
    assert_eq!(rt.cargo_problem(&v)?, Some(Hold::CargoStale.message()));
    if required {
        let preview = rt.inspect_cargo(&v, locks).await?;
        let new = preview["id"].as_str().unwrap();
        assert_ne!(old, new);
        assert_eq!(rt.prepare_cargo(&v, locks, new, 0).await?["downloaded"], 0);
    } else {
        rt.remove_cargo(&p, old)?;
    }
    assert!(rt.cargo_problem(&v)?.is_none());
    rt.preflight_cargo(&v, &rt.tree(&v).await?)?;
    Ok(())
}

#[tokio::test]
#[ignore = "pinned Kithrail checkout, bounded public registry download and a private Rust guest"]
async fn pinned_kithrail_scheduler_runs_only_the_selected_workspace_offline() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let scratch = profile.path().join("scratch");
    std::fs::create_dir(&scratch)?;
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let db = Store::open(profile.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), profile.path().into(), None)?;
    let mut spec = scheduler()?;
    spec.repos[0].revision = kithrail_project::inspect(&source).await?.revision;
    let project = db.create(spec.clone())?;
    let before = db.record_ids(&project)?;
    let mut a = Assignment::new(spec.clone());
    a.roots.insert("kithrail".into(), source);
    let mut vm = environment(&scratch)?;
    vm.limits.cores = 2;
    vm.limits.memory_mib = 2048;
    vm.limits.disk_mib = 1536;
    vm.limits.seconds = 900;
    vm.limits.transfer_mib = 128;
    vm.require_compatible(&spec)?;
    rt.configure(Settings {
        vm: Some(vm.clone()),
        projects: Map::from([(project.clone(), a)]),
        ..Default::default()
    })?;
    let v = db.view(&project)?;
    let locks = &spec.dependencies;
    assert!(rt.cargo_problem(&v)?.is_some());
    let plan = rt.inspect_cargo(&v, locks).await?;
    let packages = plan["plan"]["packages"].as_array().unwrap();
    assert!(!packages.is_empty() && packages.len() < 100);
    assert!(
        !packages
            .iter()
            .any(|p| matches!(p["name"].as_str(), Some("iroh" | "tauri" | "tokio")))
    );
    assert_eq!(plan["cached"], 0);
    let id = plan["id"].as_str().unwrap();
    assert!(rt.prepare_cargo(&v, locks, id, 0).await.is_err());
    assert!(rt.prepare_cargo(&v, locks, "obsolete", 64).await.is_err());
    let result = rt.prepare_cargo(&v, locks, id, 64).await?;
    println!(
        "{} packages downloaded in {} bytes",
        packages.len(),
        result["downloaded"]
    );
    assert!((1..=64 * 1048576).contains(&result["downloaded"].as_u64().unwrap()));
    assert_eq!(rt.prepare_cargo(&v, locks, id, 0).await?["downloaded"], 0);
    assert!(rt.cargo_problem(&v)?.is_none());
    let tree = rt.tree(&v).await?;
    let mut guest =
        kithrail_isolation::Session::for_tree(&vm, CancellationToken::new(), &tree).await?;
    rt.materialize(&mut guest, &v, &tree).await?;
    let report = guest.reports(&spec, "scheduler").await?.pop().unwrap();
    println!("{} {}", report.stdout, report.stderr);
    guest.finish().await?;
    report.verify(&spec, "scheduler")?;
    for proof in [
        "punctuation_is_not_a_result ... ok",
        "unspecified_guest_minima_do_not_change_prior_signed_records ... ok",
        "graph_rejects_cycles_and_missing_dependencies ... ok",
        "bounded_exploration_and_eligibility ... ok",
        "permission_names_cannot_authorize_development ... ok",
        "account_pressure_is_local_and_never_overrides_grants ... ok",
    ] {
        assert!(report.stdout.contains(proof), "missing {proof}");
    }
    rt.remove_cargo(&project, id)?;
    assert!(rt.cargo_problem(&v)?.is_some());
    assert_eq!(db.package_usage()?, 0);
    assert_eq!(db.record_ids(&project)?, before);
    Ok(())
}

#[tokio::test]
#[ignore = "pinned source checkout, bounded registry download and a private Linux guest"]
async fn pinned_kithrail_development_checks_the_combined_sources() -> Result<()> {
    development_suite(false).await
}

#[tokio::test]
#[ignore = "pinned Kithrail runtime source, bounded registry download and an isolated Linux build"]
async fn pinned_kithrail_runtime_checks_the_orchestration_and_its_dependencies() -> Result<()> {
    development_suite(true).await
}

async fn development_suite(runtime: bool) -> Result<()> {
    let profile = tempfile::tempdir()?;
    let scratch = profile.path().join("scratch");
    std::fs::create_dir(&scratch)?;
    let source = std::env::var_os("KITHRAIL_SELF_CHECKOUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .canonicalize()?;
    let preview = kithrail_project::CheckoutRequest {
        preset: if runtime {
            kithrail_project::Preset::KithrailRuntime
        } else {
            kithrail_project::Preset::KithrailDevelopment
        },
        roots: Map::from([("kithrail".into(), source.clone())]),
        hosted_providers: Default::default(),
        allowed_model_licenses: None,
        name: None,
    }
    .preview()
    .await?;
    let spec = preview.spec;
    let db = Store::open(profile.path().join("db"), Identity::generate())?;
    let rt = Runtime::new(db.clone(), profile.path().into(), None)?;
    let p = db.create(spec.clone())?;
    let mut assignment = Assignment::new(spec.clone());
    assignment.roots.insert("kithrail".into(), source);
    let mut vm = environment(&scratch)?;
    vm.limits.cores = spec.guest_requirements.cores;
    vm.limits.memory_mib = spec.guest_requirements.memory_mib;
    vm.limits.disk_mib = spec.min_disk_mib.try_into()?;
    vm.limits.seconds = spec.guest_requirements.seconds;
    vm.limits.transfer_mib = spec.guest_requirements.transfer_mib;
    vm.require_compatible(&spec)?;
    rt.configure(Settings {
        vm: Some(vm.clone()),
        projects: Map::from([(p.clone(), assignment)]),
        ..Default::default()
    })?;
    let v = rt.access(&p)?;
    let locks = &spec.dependencies;
    let preview = rt.inspect_cargo(&v, locks).await?;
    let packages = preview["plan"]["packages"].as_array().unwrap();
    if runtime {
        assert!(!packages.is_empty() && packages.len() < 850);
        for name in ["iroh", "rusqlite", "openssl-sys"] {
            assert!(packages.iter().any(|p| p["name"] == name), "missing {name}");
        }
        assert!(!packages.iter().any(|p| p["name"] == "tauri"));
    } else {
        assert!(!packages.is_empty() && packages.len() < 220);
        assert!(
            !packages
                .iter()
                .any(|p| matches!(p["name"].as_str(), Some("iroh" | "tauri" | "rusqlite")))
        );
    }
    let id = preview["id"].as_str().unwrap();
    let layer = rt
        .prepare_cargo(&v, locks, id, if runtime { 256 } else { 96 })
        .await?;
    println!("{} packages, {} bytes", packages.len(), layer["downloaded"]);
    assert_eq!(rt.prepare_cargo(&v, locks, id, 0).await?["downloaded"], 0);
    let tree = rt.tree(&v).await?;
    let mut guest =
        kithrail_isolation::Session::for_tree(&vm, CancellationToken::new(), &tree).await?;
    rt.materialize(&mut guest, &v, &tree).await?;
    let report = guest.reports(&spec, "development").await?.pop().unwrap();
    println!("{} {}", report.stdout, report.stderr);
    guest.finish().await?;
    report.verify(&spec, "development")?;
    assert_eq!(report.status, 0);
    ensure!(
        report
            .stdout
            .contains("Verified scheduler priority contract"),
        "the independent scheduler priority check did not complete"
    );
    // Each whole crate in the approved checkout must appear once in the
    // guest's completed workspace. Single-file inputs are support files.
    let mut expected: Vec<_> = spec.repos[0]
        .inputs
        .iter()
        .filter_map(|path| path.strip_prefix("crates/"))
        .filter(|name| !name.contains('/'))
        .collect();
    let header = format!("Kithrail development {} crates, ", expected.len());
    ensure!(
        report.stdout.lines().any(|line| line.starts_with(&header)),
        "missing {header}"
    );
    let mut summaries = report
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("Passed workspace checks for "));
    let mut checked: Vec<_> = summaries
        .next()
        .context("missing completed workspace")?
        .split(", ")
        .collect();
    ensure!(summaries.next().is_none(), "ambiguous workspace report");
    expected.sort_unstable();
    checked.sort_unstable();
    assert_eq!(checked, expected);
    if runtime {
        assert!(checked.contains(&"fleet"));
        assert!(report.stdout.contains("test result: ok."));
    } else {
        for proof in [
            "every_part_is_reproducible ... ok",
            "bounded_exploration_and_eligibility ... ok",
            "connected_scopes_are_local_and_bound_to_reviewable_changes ... ok",
        ] {
            assert!(report.stdout.contains(proof), "missing {proof}");
        }
    }
    assert!(std::fs::read_dir(scratch)?.next().is_none());
    Ok(())
}
