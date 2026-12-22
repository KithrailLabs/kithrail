//! Exercises the real, pinned Studio exporter. Only its selected files
//! and the minimal dependencies of Studio's shared-code selection enter
//! the guest. The receiver is a tiny disposable test repository.
#[path = "../src/graphics/shelter.rs"]
mod shelter;
mod support;
use anyhow::{Context, Result, ensure};
use kithrail_core::{ProjectSpec, Repository};
use kithrail_isolation::{Config, Limits, Session};
use kithrail_project::{ChangeSet, Edit, Proposal, Roots, Tree};
use std::{fs, path::PathBuf};
use tokio_util::sync::CancellationToken;

#[tokio::test]
#[ignore = "requires pinned game source, a local VM and the offline Studio development layer"]
async fn studio_roundtrip() -> Result<()> {
    let run = tempfile::tempdir()?;
    let game = run.path().join("game.godot");
    fs::create_dir(&game)?;
    fs::write(
        game.join("project.godot"),
        "config_version=5\n[display]\nwindow/size/viewport_width=1024\nwindow/size/viewport_height=640\n",
    )?;
    fs::write(
        game.join("Preview.gd"),
        include_bytes!("../../../examples/station/Preview.gd"),
    )?;
    let git = |args: &[&str]| -> Result<String> {
        let out = std::process::Command::new("/usr/bin/git")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", run.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&game)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()?;
        ensure!(out.status.success(), "Git fixture setup failed");
        Ok(String::from_utf8(out.stdout)?.trim().into())
    };
    let pilot: ProjectSpec = kithrail_project::Preset::GamePilot.reviewed_pilot()?;
    let repos = PathBuf::from(std::env::var("KITHRAIL_PILOT")?);
    // Run the *pinned* upstream check in the networkless guest, against a
    // small exported manifest. No local working copy is executed or edited.
    let check = std::process::Command::new("/usr/bin/git")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", run.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .current_dir(repos.join("game.godot"))
        .args([
            "cat-file",
            "blob",
            &format!("{}:Tools/verify_shared_export.sh", pilot.repos[1].revision),
        ])
        .output()?;
    ensure!(
        check.status.success() && check.stdout.len() < 16384,
        "missing pinned export check"
    );
    fs::create_dir(game.join("Tools"))?;
    fs::write(game.join("Tools/verify_shared_export.sh"), check.stdout)?;
    git(&["init", "-qb", "main"])?;
    git(&[
        "add",
        "project.godot",
        "Preview.gd",
        "Tools/verify_shared_export.sh",
    ])?;
    git(&["commit", "-qm", "empty receiver"])?;
    let shared = repos.join("game.shared");
    let roots = Roots::from([
        ("game.shared".into(), shared),
        ("game.godot".into(), game.clone()),
    ]);
    let mut spec = ProjectSpec::observe("Studio test", "Verify source-first development");
    spec.tools = pilot.tools;
    spec.git_metadata = pilot.git_metadata;
    spec.tools.push(kithrail_protocol::prop::TOOL.into());
    spec.toolchains = pilot
        .toolchains
        .into_iter()
        .filter(|(k, _)| {
            matches!(
                k.as_str(),
                "git"
                    | "studio"
                    | "rust"
                    | "godot"
                    | "display"
                    | "jq"
                    | "sha256sum"
                    | "cp"
                    | "bash"
            )
        })
        .collect();
    let mut source = pilot.repos[0].clone();
    let binding = support::binding(&source, &roots).await?;
    source
        .generated
        .push("src/world/props/kithrail-station/asset.glb".into());
    source.inputs = [
        "src/world/props/kithrail-station",
        "viewer/project.godot",
        "viewer/rust/export",
        "src/ui/kithrail-exercise",
        "src/rust/Cargo.toml",
        "viewer/rust/studio/src/pack_task.rs",
        "viewer/rust/studio/src/terrain_pack.rs",
        &format!("src/rust/{binding}/Cargo.toml"),
        &format!("src/rust/{binding}/src/character/import.rs"),
        "src/rust/kithrail-example",
        "src/character/human/physics/body/asset.json",
        "src/character/human/shaders/skin/asset.gdshader",
        "src/character/human/shaders/hair/asset.gdshader",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    spec.repos.push(source);
    spec.repos.push(Repository {
        name: "game.godot".into(),
        remote: "fixture/game".into(),
        revision: git(&["rev-parse", "HEAD"])?,
        branch: "main".into(),
        inputs: vec![
            "project.godot".into(),
            "Preview.gd".into(),
            "Tools".into(),
            "rust/shared".into(),
            "assets/shared".into(),
            "shared-export.json".into(),
        ],
        writable: vec![],
        generated: pilot.repos[1].generated.clone(),
        excluded: vec![],
    });
    let cfg = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: run.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 3,
            memory_mib: 2048,
            disk_mib: 2048,
            seconds: 420,
            ..Limits::default()
        },
    };
    for (name, visual, cmd) in [
        (
            "export",
            false,
            vec!["bash", "Tools/verify_shared_export.sh"],
        ),
        (
            "boarding",
            false,
            vec![
                "/bin/sh",
                "-ec",
                "rustc --edition=2024 -C linker=rust-lld --test rust/shared/kithrail-example/station.rs -o ../boarding && ../boarding",
            ],
        ),
        (
            "shelter",
            true,
            vec![
                "godot",
                "--path",
                ".",
                "--script",
                "Preview.gd",
                "--rendering-method",
                "gl_compatibility",
                "--rendering-driver",
                "opengl3",
                "--audio-driver",
                "Dummy",
            ],
        ),
    ] {
        spec.checks.push(kithrail_core::Check {
            name: name.into(),
            repo: "game.godot".into(),
            visual,
            capture_after_stdout: visual
                .then(|| "Bayline Shelter loaded from the receiving project".into()),
            expected_stdout: None,
            argv: cmd.into_iter().map(str::to_owned).collect(),
        });
    }
    spec.check()?;
    cfg.require_compatible(&spec)?;
    let tree = Tree::open(&spec, &roots, 16 * 1024 * 1024).await?;
    println!(
        "Testing {} authorized files ({} bytes) with the pinned Studio CLI",
        tree.files.len(),
        tree.total
    );
    let mut proposed = ChangeSet::create(
        &tree,
        "station",
        Proposal {
            summary: "Add a station label and shared route code".into(),
            edits: vec![
                Edit {
                    repo: "game.shared".into(),
                    path: "src/world/props/kithrail-station/prop.kithrail.json".into(),
                    content: include_str!("../../../examples/station/prop.kithrail.json").into(),
                    remove: false,
                },
                Edit {
                    repo: "game.shared".into(),
                    path: "src/ui/kithrail-exercise/asset.txt".into(),
                    content: "North station\n".into(),
                    remove: false,
                },
                Edit {
                    repo: "game.shared".into(),
                    path: "src/rust/kithrail-example/station.rs".into(),
                    content: include_str!("../../../examples/station/station.rs").into(),
                    remove: false,
                },
            ],
        },
    )?;
    let mut author = Session::boot(&cfg, CancellationToken::new()).await?;
    author.materialize(&tree).await?;
    author
        .prepare_change(&tree, "station", &mut proposed)
        .await?;
    author.finish().await?;
    let asset = "game.godot/assets/shared/ui/kithrail-exercise/asset.txt";
    let code = "game.godot/rust/shared/kithrail-example/station.rs";
    let manifest = "game.godot/shared-export.json";
    let shelter = "game.godot/assets/shared/world/props/kithrail-station/asset.glb";
    let master = "game.shared/src/world/props/kithrail-station/asset.glb";
    for target in [asset, code, manifest, shelter] {
        assert!(
            proposed.changes.iter().any(
                |c| c.destination() == target && c.producer.as_deref() == Some("export_assets")
            )
        );
    }
    let patch = proposed.patch(&tree, "game.godot").await?;
    fs::write(run.path().join("game.patch"), &patch)?;
    git(&["apply", "--check", "--binary", "../game.patch"])?;
    let mut reviewer = Session::boot(&cfg, CancellationToken::new()).await?;
    reviewer.materialize(&tree).await?;
    reviewer.apply(&tree, "station", &proposed).await?;
    assert_eq!(reviewer.read(asset, 128).await?, b"North station\n");
    let glb = reviewer.read(shelter, 512 * 1024).await?;
    assert!(glb.len() > 60000 && glb.starts_with(b"glTF"));
    assert_eq!(reviewer.read(master, 512 * 1024).await?, glb);
    println!(
        "{} bytes of GLB exported intact, Git patch applies cleanly",
        glb.len()
    );
    let bytes = reviewer.read(manifest, 128 * 1024).await?;
    let document: serde_json::Value = serde_json::from_slice(&bytes)?;
    let row = &document["files"]["assets/shared/ui/kithrail-exercise/asset.txt"];
    assert_eq!(row["source_revision"], spec.repos[0].revision);
    assert_eq!(row["source_dirty"], true);
    let digest = kithrail_core::digest(&proposed);
    let reports = reviewer.reports(&spec, &digest).await?;
    assert_eq!(reports.len(), 3);
    for report in &reports {
        println!(
            "{} status {} {} {}",
            report.check, report.status, report.stdout, report.stderr
        );
    }
    for report in reports {
        report.verify(&spec, &digest)?;
        if report.check == "export" {
            assert!(report.stdout.contains(&format!(
                "Verified {} shared export records.",
                document["files"].as_object().unwrap().len()
            )));
        } else if report.check == "boarding" {
            assert!(report.stdout.contains("2 passed"));
        } else {
            assert!(
                report.stdout.contains("Bayline Shelter loaded")
                    && !report.stderr.contains("ERROR")
            );
            let png = report.review_png()?;
            if let Some(dest) = std::env::var_os("KITHRAIL_TEST_CAPTURE") {
                use std::io::Write;
                fs::File::create_new(dest)?.write_all(&png)?;
            }
            shelter::pixels(&png)?;
        }
    }
    reviewer.finish().await?;
    println!(
        "{} generated outputs including code, asset and manifest reproduced in a clean VM",
        proposed.changes.len() - 3
    );
    let file = proposed
        .changes
        .iter_mut()
        .find(|c| c.destination() == asset)
        .unwrap();
    file.data = Some(kithrail_protocol::b64(b"incorrect output"));
    let mut tamper = Session::boot(&cfg, CancellationToken::new()).await?;
    tamper.materialize(&tree).await?;
    let error = tamper.apply(&tree, "station", &proposed).await.unwrap_err();
    assert!(
        error.to_string().contains("differs from candidate"),
        "{error:#}"
    );
    tamper.finish().await?;
    assert!(!game.join("shared-export.json").exists() && !game.join("assets").exists());
    println!("Independently generated output blocked the tampered candidate");
    Ok(())
}

/// The pinned Studio MCP server and mailbox library are real. A small
/// purpose-built Godot scene answers the mailbox because the full game
/// extension is Linux x86-only. This is an interface test, not a playtest.
#[tokio::test]
#[ignore = "requires --game ARM image with the pilot registry and pinned Studio MCP sources"]
async fn actual_studio_mcp_with_fixture_viewer() -> Result<()> {
    use kithrail_protocol::{Reply, unb64};
    use serde_json::json;
    let run = tempfile::tempdir()?;
    let mut approved: ProjectSpec = kithrail_project::Preset::GamePilot.reviewed_pilot()?;
    approved.repos[0].inputs = vec!["viewer".into(), "src/ui".into()];
    let mut source = approved.repos[0].clone();
    source.inputs = ["viewer/mcp", "viewer/rust/mailbox", "viewer/rust/build"]
        .map(str::to_owned)
        .into();
    let mut inputs = ProjectSpec::observe("MCP", "Studio mailbox interface test");
    inputs.repos = vec![source];
    let base = PathBuf::from(std::env::var("KITHRAIL_PILOT")?).join("game.shared");
    let tree = Tree::open(
        &inputs,
        &Roots::from([("game.shared".into(), base)]),
        8 * 1024 * 1024,
    )
    .await?;
    let cfg = Config {
        image: std::env::var_os("KITHRAIL_IMAGE")
            .context("KITHRAIL_IMAGE")?
            .into(),
        helper: std::env::var_os("KITHRAIL_VM")
            .context("KITHRAIL_VM")?
            .into(),
        scratch: run.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 2,
            memory_mib: 2048,
            disk_mib: 1024,
            seconds: 300,
            ..Limits::default()
        },
    };
    let mut vm = Session::boot(&cfg, CancellationToken::new()).await?;
    vm.materialize(&tree).await?;
    vm.seed("game.shared/viewer/rust/build/src/main.rs",br#"fn main(){
        use std::{env,fs,path::PathBuf,process::Command};
        assert!(Command::new("cargo").args(["build","--locked","--offline","--manifest-path","viewer/mcp/Cargo.toml"]).status().unwrap().success());
        fs::create_dir_all("viewer/.studio-bin").unwrap();
        let root=PathBuf::from(env::var_os("CARGO_TARGET_DIR").unwrap()).join("debug");
        let programs: Vec<_> = fs::read_dir(root).unwrap().map(|entry| entry.unwrap().path())
            .filter(|p| p.is_file() && p.file_name().unwrap().to_string_lossy().ends_with("-studio-mcp")).collect();
        assert_eq!(programs.len(), 1);
        let program=&programs[0];
        fs::copy(program, PathBuf::from("viewer/.studio-bin").join(program.file_name().unwrap())).unwrap();
    }"#,false).await?;
    vm.seed(
        "game.shared/viewer/project.godot",
        br#"config_version=5
[application]
config/name="Mailbox fixture"
run/main_scene="res://fixture.tscn"
boot_splash/show_image=false
[display]
window/size/viewport_width=640
window/size/viewport_height=400
[rendering]
renderer/rendering_method="gl_compatibility"
"#,
        false,
    )
    .await?;
    vm.seed(
        "game.shared/viewer/fixture.tscn",
        br#"[gd_scene load_steps=2 format=3]
[ext_resource type="Script" path="res://fixture.gd" id="1"]
[node name="Fixture" type="Node2D"]
script = ExtResource("1")
"#,
        false,
    )
    .await?;
    vm.seed("game.shared/viewer/fixture.gd",br#"extends Node2D
const ROOT = "res://.review_bridge/"
const SESSION = "456-789"
var selected = ""
func _ready():
    DirAccess.make_dir_recursive_absolute(ROOT+"requests")
    DirAccess.make_dir_recursive_absolute(ROOT+"responses")
func _draw():
    draw_rect(Rect2(0, 0, 640, 400), Color.DARK_BLUE)
    draw_rect(Rect2(0, 200, 640, 200), Color.ORANGE)
func write_packet(path, content):
    var f = FileAccess.open(ROOT+path+".tmp", FileAccess.WRITE)
    f.store_string(JSON.stringify(content))
    f.close()
    DirAccess.rename_absolute(ROOT+path+".tmp",ROOT+path)
func _process(delta):
    if Engine.get_frames_drawn()<3:
        return
    write_packet("session.json",{"session":SESSION,"protocol":1,"updated":Time.get_unix_time_from_system()})
    for filename in DirAccess.get_files_at(ROOT+"requests"):
        if not filename.ends_with(".json"):
            continue
        var path = ROOT+"requests/"+filename
        var req = JSON.parse_string(FileAccess.get_file_as_string(path))
        if not req or req.session!=SESSION:
            continue
        DirAccess.remove_absolute(path)
        var packet = {"session":req.session,"id":req.id,"ok":true}
        if req.method=="list_assets":
            packet.assets = ["ui/platform.glb"]
        elif req.method=="select_asset":
            selected = req.params.asset_id
            packet.selected = selected
        elif req.method=="capture_screenshot":
            var image = get_viewport().get_texture().get_image()
            image.save_png(ROOT+"responses/"+req.id+".png")
            packet.capture_id = req.id
            packet.width = image.get_width()
            packet.height = image.get_height()
            packet.asset = selected
        else:
            packet.ok = false
        write_packet("responses/"+filename,packet)
"#,false).await?;
    let empty = serde_json::Map::new();
    assert!(
        vm.mcp(&approved, "game.shared", "export_assets", empty.clone())
            .await
            .is_err()
    );
    for path in ["../src/bad", ".env", "art/not-granted.glb"] {
        let args = json!({"asset_id":path}).as_object().unwrap().clone();
        assert!(
            vm.mcp(&approved, "game.shared", "select_asset", args)
                .await
                .is_err()
        );
    }
    let Reply::Mcp { result } = vm
        .mcp(&approved, "game.shared", "list_assets", empty.clone())
        .await?
    else {
        unreachable!()
    };
    ensure!(
        result.to_string().contains("ui/platform.glb"),
        "unexpected listing {result}"
    );
    let args = json!({"asset_id":"ui/platform.glb"})
        .as_object()
        .unwrap()
        .clone();
    let Reply::Mcp { result } = vm
        .mcp(&approved, "game.shared", "select_asset", args)
        .await?
    else {
        unreachable!()
    };
    ensure!(
        result.to_string().contains("ui/platform.glb"),
        "selection not acknowledged"
    );
    let Reply::Mcp { result } = vm
        .mcp(&approved, "game.shared", "capture_screenshot", empty)
        .await?
    else {
        unreachable!()
    };
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("ui/platform.glb")
    );
    let png = unb64(result["content"][1]["data"].as_str().unwrap())?;
    let reviewed = kithrail_isolation::Report::clean_png(&png)?;
    assert!(reviewed.len() > 100);
    assert!(vm.reports(&approved, "invalid").await.is_err());
    vm.finish().await?;
    println!(
        "The official MCP server listed and selected the fixture, and returned a {} byte viewport capture",
        png.len()
    );
    Ok(())
}

/// Verify the entire *existing* receiving snapshot in a fresh private guest.
/// No game build or extension is launched. The manifest check is a portable
/// shell command and needs no Linux x86-64 binaries from the game.
#[tokio::test]
#[ignore = "requires game.godot at the pilot revision, a private guest and the game tools"]
async fn pinned_export_baseline() -> Result<()> {
    let root = tempfile::tempdir()?;
    let pilot: ProjectSpec = kithrail_project::Preset::GamePilot.reviewed_pilot()?;
    let repo = PathBuf::from(std::env::var("KITHRAIL_PILOT")?)
        .join("game.godot")
        .canonicalize()?;
    let roots = Roots::from([("game.godot".into(), repo)]);
    let mut spec = ProjectSpec::observe(
        "Export baseline",
        "Check the complete pinned export manifest in isolation",
    );
    let mut receiving = pilot.repos[1].clone();
    receiving.inputs = [
        "Tools/verify_shared_export.sh",
        "rust/shared",
        "assets/shared",
        "shared-export.json",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    receiving.writable.clear();
    receiving.generated.clear();
    receiving.excluded.clear();
    spec.repos.push(receiving);
    spec.toolchains = pilot
        .toolchains
        .into_iter()
        .filter(|(k, _)| matches!(k.as_str(), "bash" | "jq" | "sha256sum" | "cp"))
        .collect();
    spec.checks.push(
        pilot
            .checks
            .into_iter()
            .find(|c| c.name == "export")
            .unwrap(),
    );
    spec.check()?;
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
            memory_mib: 1024,
            disk_mib: 512,
            seconds: 2700,
            transfer_mib: 16384,
            ..Limits::default()
        },
    };
    ensure!(
        cfg.compatible(&spec),
        "requires an image with the game export tools"
    );
    let tree = Tree::open(&spec, &roots, 12 * 1024 * 1048576u64).await?;
    let manifest = tree.reader().read("game.godot/shared-export.json").await?;
    let data: serde_json::Value = serde_json::from_slice(&manifest)?;
    let count = data["files"].as_object().context("export files")?.len();
    ensure!(
        count > 1000 && tree.total > 5 * 1024 * 1048576u64,
        "unexpected fixture"
    );
    println!(
        "Verifying {count} manifest records against {} pinned inputs ({} bytes)",
        tree.files.len(),
        tree.total
    );
    let mut session = Session::for_tree(&cfg, CancellationToken::new(), &tree).await?;
    session.materialize(&tree).await?;
    assert_eq!(session.source_stats(), Some((0, 0)));
    let digest = kithrail_core::digest(&spec);
    let reports = session.reports(&spec, &digest).await?;
    let stats = session.source_stats().unwrap();
    session.finish().await?;
    assert_eq!(reports.len(), 1);
    let report = &reports[0];
    println!(
        "{} status {} after {} ms, {} fetched files and {} source bytes. {} {}",
        report.check, report.status, report.millis, stats.0, stats.1, report.stdout, report.stderr
    );
    report.verify(&spec, &digest)?;
    ensure!(
        report.status == 0
            && report
                .stdout
                .contains(&format!("Verified {count} shared export records.")),
        "manifest verification failed"
    );
    Ok(())
}

#[test]
fn the_ground_cannot_take_the_place_of_missing_wall_panels() {
    let mut frame = [180u8, 233, 210].repeat(1024 * 640);
    for row in frame
        .as_chunks_mut::<{ 1024 * 3 }>()
        .0
        .iter_mut()
        .skip(100)
        .take(50)
    {
        row[300 * 3..600 * 3].copy_from_slice(&[255, 157, 90].repeat(300));
    }
    assert!(shelter::check_parts(&frame).is_err());
    for row in frame
        .as_chunks_mut::<{ 1024 * 3 }>()
        .0
        .iter_mut()
        .skip(230)
        .take(50)
    {
        row[400 * 3..600 * 3].copy_from_slice(&[30, 95, 95].repeat(200));
    }
    shelter::check_parts(&frame).unwrap();
    frame.reverse();
    assert!(shelter::check_parts(&frame).is_err());
}
