//! Local graphics check. Every input and command is part of the binary.
//! No command, checkout path, guest file or environment comes from the client.
use super::*;
use kithrail_protocol::prop::Prop;
use std::collections::BTreeSet;
mod shelter;

const RECIPE: &[u8] = include_bytes!("../../../examples/station/prop.kithrail.json");
const SCRIPT: &[u8] = include_bytes!("graphics/station.py");
const PREVIEW: &[u8] = include_bytes!("../../../examples/station/Preview.gd");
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

fn compare(reference: &[u8], exported: &[u8]) -> Result<usize> {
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
    ensure!(
        changed <= 655,
        "more than 0.1% of the rendered pixels changed after export"
    );
    Ok(changed)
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

fn recipe(blender: bool) -> ProjectSpec {
    let mut spec = ProjectSpec::observe("Shelter exchange", "Verify Blender export in Godot");
    spec.toolchains
        .insert("display".into(), "xvfb-software".into());
    if blender {
        spec.architecture = "x86_64".into();
        spec.toolchains.insert("blender".into(), "5.1.2".into());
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
    }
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
    spec.checks.push(baseline);
    if blender {
        spec.checks.push(preview);
    }
    spec.toolchains
        .insert("godot".into(), "4.7.2-standard".into());
    spec
}

#[derive(Debug, Serialize)]
pub struct GraphicsTest {
    pub arch: &'static str,
    pub elapsed_millis: u64,
    pub memory_mib: u32,
    pub disk_mib: u32,
    pub triangles: usize,
    pub colors: usize,
    pub roof_pixels: usize,
    pub wall_pixels: usize,
    /// Present only when the export was independently rendered and compared.
    pub changed_pixels: Option<usize>,
    pub png_blake3: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

pub(crate) struct Scene {
    pub image: Vec<u8>,
    pub triangles: usize,
    pub colors: usize,
    pub roof_pixels: usize,
    pub wall_pixels: usize,
    pub changed_pixels: Option<usize>,
}

fn limit(mut vm: Config) -> Result<Config> {
    vm.limits.check()?;
    vm.limits.cores = 1;
    vm.limits.memory_mib = vm.limits.memory_mib.min(1536);
    vm.limits.disk_mib = vm.limits.disk_mib.min(256);
    vm.limits.pids = vm.limits.pids.min(128);
    vm.limits.seconds = vm.limits.seconds.min(180);
    vm.limits.transfer_mib = vm.limits.transfer_mib.min(8);
    ensure!(
        vm.limits.transfer_mib > 0,
        "allow at least 1 MiB of guest transfers to run the test"
    );
    vm.diagnostics = false;
    Ok(vm)
}

pub fn graphics_config(config: Config, blender: bool) -> Result<Config> {
    let vm = limit(config)?;
    vm.require_compatible(&recipe(blender))?;
    Ok(vm)
}

/// Run the packaged scene only. Return the preview after the private
/// workspace has been removed and the cancellation token rechecked.
pub async fn test_graphics(
    config: Config,
    blender: bool,
    preview: bool,
    token: CancellationToken,
) -> Result<GraphicsTest> {
    let vm = graphics_config(config, blender)?;
    let start = Instant::now();
    ensure!(!token.is_cancelled(), "graphics test cancelled");
    let mut guest = Session::boot(&vm, token.clone()).await?;
    let scratch = guest._volume.path().to_owned();
    let outcome = render(&mut guest, blender).await;
    let shutdown = guest.finish().await;
    let scene = outcome?;
    shutdown.context("graphics guest did not shut down")?;
    ensure!(!scratch.try_exists()?, "graphics workspace cleanup failed");
    ensure!(!token.is_cancelled(), "graphics test cancelled");
    Ok(GraphicsTest {
        arch: std::env::consts::ARCH,
        elapsed_millis: start.elapsed().as_millis() as u64,
        memory_mib: vm.limits.memory_mib,
        disk_mib: vm.limits.disk_mib,
        triangles: scene.triangles,
        colors: scene.colors,
        roof_pixels: scene.roof_pixels,
        wall_pixels: scene.wall_pixels,
        changed_pixels: scene.changed_pixels,
        png_blake3: blake3::hash(&scene.image).to_hex().to_string(),
        preview: preview.then(|| b64(&scene.image)),
    })
}

pub(crate) async fn render(vm: &mut Session, blender: bool) -> Result<Scene> {
    let prop = Prop::parse(RECIPE)?;
    let triangles = prop.vertex_count() / 3;
    let colors = prop
        .parts
        .iter()
        .map(|part| part.rgb)
        .collect::<BTreeSet<_>>()
        .len();
    let expected = format!("Shelter round trip {triangles} {colors}");
    let original = vm.compile_prop(RECIPE).await?;
    let artifact = blake3::hash(&original).to_hex().to_string();
    vm.seed(
        "reference/assets/shared/world/props/kithrail-station/asset.glb",
        &original,
        false,
    )
    .await?;
    if blender {
        vm.seed("station/original.glb", &original, false).await?;
        vm.seed("station/roundtrip.py", SCRIPT, false).await?;
    }
    for repo in ["reference", "station"]
        .into_iter()
        .take(1 + usize::from(blender))
    {
        vm.seed(&format!("{repo}/Preview.gd"), PREVIEW, false)
            .await?;
        vm.seed(&format!("{repo}/project.godot"), b"config_version=5\n[display]\nwindow/size/viewport_width=1024\nwindow/size/viewport_height=640\n", false).await?;
    }
    let spec = recipe(blender);
    let mut reference = None;
    for (index, check) in spec.checks.iter().enumerate() {
        let report = vm.check_report(&spec, &artifact, index).await?;
        report.verify(&spec, &artifact)?;
        let marker = if check.visual { CUE } else { &expected };
        ensure!(
            report.stdout.lines().filter(|line| *line == marker).count() == 1
                && !report.stderr.contains("ERROR:"),
            "missing or invalid result for {}",
            check.name
        );
        if !check.visual {
            continue;
        }
        ensure!(
            report.stdout.contains("4.7.2.stable") && report.stdout.contains("llvmpipe"),
            "expected standard Godot 4.7.2 with software graphics"
        );
        let image = report.review_png()?;
        let (pixels, roof_pixels, wall_pixels) = shelter::pixels(&image)?;
        if blender && check.name == "baseline" {
            reference = Some(pixels);
            continue;
        }
        let changed_pixels = if blender {
            Some(compare(
                reference.as_deref().context("missing original frame")?,
                &pixels,
            )?)
        } else {
            None
        };
        return Ok(Scene {
            image,
            triangles,
            colors,
            roof_pixels,
            wall_pixels,
            changed_pixels,
        });
    }
    bail!("no graphics result")
}

#[test]
fn a_graphics_test_preserves_restrictive_limits_and_requires_its_tools() {
    let mut config = Config {
        image: PathBuf::new(),
        helper: PathBuf::new(),
        scratch: PathBuf::new(),
        diagnostics: true,
        limits: Limits::default(),
    };
    config.limits.memory_mib = 512;
    config.limits.disk_mib = 96;
    config.limits.transfer_mib = 2;
    config.limits.min_free_mib = 3500;
    config.limits.seconds = 19;
    config.limits.pids = 32;
    let mut vm = limit(config).unwrap();
    assert_eq!(
        (
            vm.limits.cores,
            vm.limits.memory_mib,
            vm.limits.disk_mib,
            vm.limits.pids,
            vm.limits.seconds,
            vm.limits.transfer_mib,
            vm.limits.min_free_mib
        ),
        (1, 512, 96, 32, 19, 2, 3500)
    );
    assert!(!vm.diagnostics);
    let plain = recipe(false);
    assert_eq!(plain.checks.len(), 1);
    assert!(plain.checks[0].visual);
    assert_eq!(plain.checks[0].capture_after_stdout.as_deref(), Some(CUE));
    assert!(vm.limits.gaps(&plain, &plain.toolchains).is_empty());
    assert!(!vm.limits.gaps(&recipe(true), &plain.toolchains).is_empty());
    assert!(vm.require_compatible(&plain).is_err());
    vm.limits.transfer_mib = 0;
    assert!(limit(vm).is_err());
}
