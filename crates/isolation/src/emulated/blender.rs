//! Public offline asset exercise. Only the validated vertex buffer and the
//! bounded display evidence cross the boundary. The Blender GLB stays inside.
#[path = "../../tests/support/shelter.rs"]
mod shelter;
use super::*;
use kithrail_protocol::prop::Prop;
use std::collections::BTreeSet;

const RECIPE: &[u8] = include_bytes!("../../../../examples/station/prop.kithrail.json");
const SCRIPT: &[u8] = include_bytes!("station.py");
const PREVIEW: &[u8] = include_bytes!("../../../../examples/station/Preview.gd");
const CUE: &str = "Bayline Shelter loaded from the receiving project";

fn check(name: &str, args: &[&str], cue: Option<&str>) -> Check {
    Check {
        name: name.into(),
        repo: "station".into(),
        argv: args.iter().map(|s| s.to_string()).collect(),
        visual: cue.is_some(),
        capture_after_stdout: cue.map(String::from),
        expected_stdout: None,
    }
}

fn compare(reference: &[u8], exported: &[u8]) -> Result<()> {
    ensure!(
        reference.len() == 1024 * 640 * 3 && exported.len() == reference.len(),
        "wrong frame size"
    );
    // Allow tiny edge/rounding differences when Blender reorders faces.
    let changed = reference
        .as_chunks::<3>()
        .0
        .iter()
        .zip(exported.as_chunks::<3>().0.iter())
        .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8))
        .count();
    println!("Pixels differing by more than 8 per channel, {changed} of 655360");
    ensure!(
        changed <= 655,
        "more than 0.1% of the rendered pixels changed after export"
    );
    Ok(())
}

#[test]
fn rejects_a_changed_region_and_truncated_frames() {
    let original = vec![100; 1024 * 640 * 3];
    let mut other = original.clone();
    other[0..655 * 3].fill(0);
    compare(&original, &other).unwrap();
    other[655 * 3] = 90;
    assert!(compare(&original, &other).is_err());
    assert!(compare(&[], &[]).is_err());
    assert!(compare(&original, &other[..other.len() - 3]).is_err());
}

#[tokio::test]
#[ignore = "run scripts/test_game_worker.py --suite blender with an offline Blender image"]
async fn station_roundtrip() -> Result<()> {
    let capture = capture_path("blender")?;
    let recipe = Prop::parse(RECIPE)?;
    let colors: BTreeSet<_> = recipe.parts.iter().map(|part| part.rgb).collect();
    let expected = format!(
        "Shelter round trip {} {}",
        recipe.vertex_count() / 3,
        colors.len()
    );
    let mut vm = boot("blender").await?;
    let original = vm.compile_prop(RECIPE).await?;
    let artifact = blake3::hash(&original).to_hex().to_string();
    vm.seed("station/original.glb", &original, false).await?;
    vm.seed("station/roundtrip.py", SCRIPT, false).await?;
    for repo in ["station", "reference"] {
        vm.seed(&format!("{repo}/Preview.gd"), PREVIEW, false)
            .await?;
        vm.seed(&format!("{repo}/project.godot"), b"config_version=5\n[display]\nwindow/size/viewport_width=1024\nwindow/size/viewport_height=640\n",false).await?;
    }
    vm.seed(
        "reference/assets/shared/world/props/kithrail-station/asset.glb",
        &original,
        false,
    )
    .await?;
    let mut spec = ProjectSpec::observe("Shelter exchange", "Verify Blender export in Godot");
    spec.toolchains
        .insert("display".into(), "xvfb-software".into());
    spec.checks.push(check(
        "roundtrip",
        &[
            "blender",
            "--background",
            "--factory-startup",
            "--disable-autoexec",
            "--threads",
            "1",
            "--python-exit-code",
            "1",
            "--python",
            "roundtrip.py",
        ],
        None,
    ));
    let preview = check(
        "preview",
        &[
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
        Some(CUE),
    );
    let mut baseline = preview.clone();
    baseline.name = "baseline".into();
    baseline.repo = "reference".into();
    spec.checks.extend([baseline, preview]);
    let mut reference = Vec::new();
    for (index, marker) in [expected.as_str(), CUE, CUE].into_iter().enumerate() {
        let report = vm.check_report(&spec, &artifact, index).await?;
        println!(
            "{} after {} ms, status {}\n{}\n{}",
            report.check, report.millis, report.status, report.stdout, report.stderr
        );
        report.verify(&spec, &artifact)?;
        ensure!(
            report.stdout.lines().filter(|line| *line == marker).count() == 1
                && !report.stderr.contains("ERROR:"),
            "expected {marker}"
        );
        if index > 0 {
            ensure!(
                report.stdout.contains("4.7.2.stable") && report.stdout.contains("llvmpipe"),
                "expected standard Godot 4.7.2 with software graphics"
            );
            let image = report.review_png()?;
            if index == 1 {
                reference = shelter::pixels(&image)?;
            } else {
                if let Some(path) = &capture {
                    save_capture(path, &image)?;
                }
                compare(&reference, &shelter::pixels(&image)?)?;
            }
        }
    }
    vm.send(Request::Finish).await?;
    let _ = vm.proc.kill().await;
    completed("blender")
}
