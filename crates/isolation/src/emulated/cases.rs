//! Test-only diagnostics for the pinned headless gameplay sequence. Run
//! each group with its own exit status so an early failure cannot hide later
//! failures. All setup, script extraction and execution take place in the VM.
use super::*;

// The boundaries are meaningful only for these exact files. Extract the
// actual Godot invocations and their assertions, including the grep commands.
// Do not silently reuse the line ranges on a different project revision.
const PREFIX: &str = r#"set -euo pipefail
root="$PWD"
scratch="$TMPDIR/gameplay"
sha256sum --status -c - <<'HASHES'
113afa1315c6f6019e209e19a992e6392297ff45fcca732a2a6c59090655876b  Tools/test_gameplay.sh
931412f67771569c3e10eeebaccea53759414183cfbb1d707eb84a18f0244067  rust/game/tests/engine/verify_world_timing.gd
6a3aadae62078436efe18d98b6eb5577c4f6072baeb48d22ebba1f98a5920ec6  rust/game/tests/engine/verify_shell.gd
HASHES
source "$root/Tools/local_godot_env.sh"
godot="$GODOT"
cores=("$root"/rust/shared/*-core)
test "${#cores[@]}" = 1
module="${cores[0]##*/}"
module="${module%-core}"
[[ "$module" =~ ^[a-z][a-z0-9_]*$ ]]
fixture="${cores[0]}/tests/fixtures/saves/csharp-character.json"
test -f "$fixture"
appearance_data="$scratch/appearance"
"#;

// Starting lines of the ordinary, non-shipping route after staging. Each
// section ends immediately before the next. The final case uses the default
// entry driver, not the package branch or the separate graphics map mode.
const SECTIONS: &[(&str, u16)] = &[
    ("shell", 170),
    ("devices", 183),
    ("voice", 189),
    ("motion", 195),
    ("abilities", 206),
    ("inventory", 211),
    ("creator", 217),
    ("character", 223),
    ("avatar", 226),
    ("sticks", 230),
    ("collision", 233),
    ("world-avatar", 239),
    ("pause", 245),
    ("world-clock", 251),
    ("terrain-cache", 257),
    ("feet", 264),
    ("vegetation", 267),
    ("homestead", 272),
    ("inn", 277),
    ("wildlife", 281),
    ("roads", 286),
    ("origin", 291),
    ("diagnostics", 296),
    ("sky", 302),
    ("world-menu", 308),
    ("account", 314),
    ("presence", 318),
    ("entry", 324),
];

// The upstream fixture accepts an optional capture directory and writes the
// scene after its own backdrop checks. A project could forge this file. It is
// never passed to Report::verify, a reviewer, the store or the publisher.
const TITLE: &str = r#"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export XDG_RUNTIME_DIR="$TMPDIR" XKB_CONFIG_ROOT=/usr/share/X11/xkb XLOCALEDIR=/usr/share/X11/locale
export LIBGL_DRIVERS_PATH=/opt/tools/lib/dri
mkdir "$scratch/frames"
/opt/tools/bin/Xvfb -screen 0 1024x640x24 -displayfd 1 -nolisten tcp -noreset -ac -fp built-ins > "$scratch/frames/number" &
server=$!
trap 'kill "$server" 2>/dev/null || true; wait "$server" || true' EXIT
for ((i=0;i<200;i++)); do
    test -s "$scratch/frames/number" && break
    kill -0 "$server"
    /bin/sleep .1
done
read -r number < "$scratch/frames/number"
[[ "$number" =~ ^[0-9]+$ ]]
export DISPLAY=":$number"
if test -d /opt/tools/gnu/usr/lib; then export LIBGL_DRIVERS_PATH=/usr/lib/$(uname -m)-linux-gnu/dri; fi
status=0
"$godot" --path "$scratch/project" --rendering-method gl_compatibility --rendering-driver opengl3 --audio-driver Dummy --single-window --windowed --resolution 800x480 --log-file "$scratch/graphical.log" --script res://verify_shell.gd -- "$appearance_data" "$scratch/frames" || status=$?
cp "$scratch/frames/title.png" /work/kithrail-title.png
test "$status" = 0
grep -F 'PASS native logo sequence' "$scratch/graphical.log"
if grep -Eq 'SCRIPT ERROR:|Leaked instance:|ObjectDB instances leaked' "$scratch/graphical.log"; then exit 1; fi
"#;

pub(super) async fn save_title(vm: &mut Session, path: &Path) -> Result<()> {
    let raw = vm.read("kithrail-title.png", 8 * 1024 * 1024).await?;
    let image = Report::clean_png(&raw)?;
    save_capture(path, &image)?;
    println!(
        "Recorded {}-byte menu diagnostic from the game. This file is not independent visual evidence.",
        image.len()
    );
    Ok(())
}

// Reuse only the guest's staged assets. Keep the observer, override and
// disposable save data separate from the real graphical launch.
pub(super) fn observed_entry() -> String {
    entry(
        "observe",
        include_str!("../../../../scripts/guest-entry.gd"),
    )
}

pub(super) fn entry(profile: &str, driver: &str) -> String {
    format!(
        r#"{PREFIX}
sha256sum --status -c - <<'HASHES'
dfd1467c2fc53e53b5c047165cd863b14356384aa756805c9eb71ca4a9a809d3  Tools/test_gameplay.gd
HASHES
scratch="$scratch-{profile}"
mkdir "$scratch"
folder="$TMPDIR/kithrail-launch"
test ! -e "$folder/override.cfg"
test ! -e "$folder/kithrail-entry.gd"
test ! -e "$folder/test_gameplay.gd"
ln -s "$folder" "$scratch/project"
trap 'for file in override.cfg kithrail-entry.gd test_gameplay.gd; do if test -f "$folder/$file"; then mv "$folder/$file" "$scratch/"; fi; done' EXIT
cat > "$folder/kithrail-entry.gd" <<'GDSCRIPT'
{driver}
GDSCRIPT
# Only switch the autoload to the subclass. Retain the original driver,
# frame limit, pass marker, player directory and failure paths.
sed -n '32,34p;324,340p;342,361p' Tools/test_gameplay.sh |
    sed 's/entry_test_driver=test_gameplay.gd/entry_test_driver=kithrail-entry.gd/' > "$scratch/entry.sh"
grep -q 'entry_test_driver=kithrail-entry.gd' "$scratch/entry.sh"
source "$scratch/entry.sh"
"#
    )
}

pub(super) fn append(add: &mut impl FnMut(&str, &str), capture: bool) {
    add(
        "stage-cases",
        &format!(
            r#"{PREFIX}
mkdir "$scratch"
bash Tools/stage_rust_game.sh "$scratch/project"
"#
        ),
    );
    for (i, &(name, start)) in SECTIONS.iter().enumerate() {
        let range = match SECTIONS.get(i + 1) {
            Some((_, next)) => format!("{start},{}p", next - 1),
            // Lines 32-34 select headless mode. Line 341 closes the outer
            // packaging conditional, which is not part of the entry check.
            None => format!("32,34p;{start},340p;342,361p"),
        };
        add(
            &format!("case-{name}"),
            &format!(
                r#"{PREFIX}
sed -n '{range}' Tools/test_gameplay.sh > "$scratch/{name}.sh"
test -s "$scratch/{name}.sh"
source "$scratch/{name}.sh"
"#
            ),
        );
        if name == "shell" && capture {
            add(
                "case-title",
                &format!(
                    r#"{PREFIX}
sed -n '170,178p' Tools/test_gameplay.sh | sed 's|/appearance|/title-data|g' > "$scratch/graphics.sh"
source "$scratch/graphics.sh"
{TITLE}"#
                ),
            );
        }
        if name == "world-clock" {
            // The untouched clock test above has its own result. Repeat twice
            // in new save directories. The observer inherits all assertions.
            for pass in 1..=2 {
                add(
                    &format!("case-clock-observer-{pass}"),
                    &format!(
                        r#"{PREFIX}
cp rust/game/tests/engine/verify_world_timing.gd "$scratch/project/"
cat > "$scratch/project/kithrail-clock.gd" <<'GDSCRIPT'
{}
GDSCRIPT
export "${{module^^}}_GAMEPLAY_TEST_DATA=$scratch/sample-{pass}"
"$godot" --headless --path "$scratch/project" --script res://kithrail-clock.gd --log-file "$scratch/clock-{pass}.log"
grep -F 'PASS real-time world clock and periodic save' "$scratch/clock-{pass}.log"
"#,
                        include_str!("../../../../scripts/guest-clock.gd")
                    ),
                );
            }
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    wall_ms: u64,
    world_delta_ms: f64,
    rate: f64,
    frames: u64,
    last_frame_ms: u64,
    longest_frame_ms: u64,
    first_save_ms: u64,
    second_save_ms: u64,
}

pub(super) fn validate(
    name: &str,
    status: i32,
    truncated: bool,
    out: &str,
    err: &str,
) -> Result<()> {
    ensure!(!truncated, "incomplete diagnostic output");
    if name.starts_with("case-table-approach-") {
        worktable::validate(out, err)?;
    }
    if name.starts_with("case-clock-observer-") {
        const MARKER: &str = "KITHRAIL_CLOCK ";
        ensure!(
            out.matches(MARKER).count() == 1 && !err.contains(MARKER),
            "expected exactly one world clock observation"
        );
        let record = out
            .lines()
            .find_map(|line| line.strip_prefix(MARKER))
            .context("malformed world clock observation")?;
        let s: Sample = serde_json::from_str(record)?;
        ensure!(
            s.rate > 0.
                && s.world_delta_ms >= 0.
                && s.frames > 0
                && s.wall_ms > 0
                && s.last_frame_ms <= s.longest_frame_ms,
            "invalid world clock observation"
        );
        let simulation = s.world_delta_ms / s.rate;
        ensure!(simulation.is_finite(), "invalid world clock rate");
        println!(
            "Measured {simulation:.2} ms of simulation vs {} ms elapsed across {} frames. Last interval {} ms, longest {} ms. Checkpoints {} and {} ms.",
            s.wall_ms,
            s.frames,
            s.last_frame_ms,
            s.longest_frame_ms,
            s.first_save_ms,
            s.second_save_ms
        );
    }
    ensure!(
        status == 0
            && out
                .lines()
                .any(|l| l.starts_with("PASS ") || l.starts_with("PASS: "))
            && !out.contains("ERROR:")
            && !err.contains("ERROR:"),
        "the isolated gameplay check failed"
    );
    Ok(())
}

#[test]
fn independent_cases_keep_errors_and_require_complete_samples() -> Result<()> {
    let mut names = std::collections::BTreeSet::new();
    append(&mut |name, _| assert!(names.insert(name.to_string())), true);
    assert_eq!(names.len(), SECTIONS.len() + 4);
    append(&mut |name, _| assert!(names.remove(name)), false);
    assert_eq!(names.into_iter().collect::<Vec<_>>(), ["case-title"]);
    assert!(SECTIONS.windows(2).all(|s| s[1].1 > s[0].1));
    let entry = observed_entry();
    assert!(entry.contains("extends \"res://test_gameplay.gd\""));
    assert!(entry.contains("super.stop(reason)"));
    assert!(entry.contains("sed -n '32,34p;324,340p;342,361p'"));
    let label = "case-clock-observer-1";
    let record = r#"KITHRAIL_CLOCK {"wall_ms":583,"world_delta_ms":41256,"rate":72,"frames":4,"last_frame_ms":45,"longest_frame_ms":285,"first_save_ms":8,"second_save_ms":12}"#;
    let sample = format!("{record}\nPASS clock");
    validate(label, 0, false, &sample, "")?;
    for (status, truncated, out, err) in [
        (0, false, "PASS", ""),
        (0, false, record, ""),
        (1, false, &sample, ""),
        (0, false, &sample, "ERROR: another assertion"),
        (0, true, &sample, ""),
    ] {
        assert!(validate(label, status, truncated, out, err).is_err());
    }
    assert!(validate(label, 0, false, &sample.repeat(2), "").is_err());
    assert!(validate(label, 0, false, &format!("{sample}\n{record}"), "").is_err());
    assert!(validate(label, 0, false, &sample, record).is_err());
    assert!(validate("case-devices", 1, false, "PASS earlier step", "").is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "requires the private VM helper and standard Godot toolchain"]
async fn clock_observer_preserves_success_and_failure() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let config = Config {
        image: variable("KITHRAIL_IMAGE")?,
        helper: variable("KITHRAIL_VM")?,
        scratch: scratch.path().into(),
        diagnostics: false,
        limits: Limits {
            cores: 1,
            memory_mib: 1024,
            seconds: 90,
            ..Default::default()
        },
    };
    let mut vm = Session::boot(&config, CancellationToken::new()).await?;
    vm.seed("clock/project.godot", b"config_version=5\n", false)
        .await?;
    vm.seed(
        "clock/observe.gd",
        include_bytes!("../../../../scripts/guest-clock.gd"),
        false,
    )
    .await?;
    vm.seed(
        "clock/verify_world_timing.gd",
        br#"extends SceneTree
var simulation_path := "test"
var world := 0
func _initialize() -> void:
    verify.call_deferred()
func saved(_path: String) -> Dictionary:
    return {"worldMilliseconds": world, "secondsPerRealSecond": 72.0}
func checkpoint() -> void:
    world += 7200
func fail(reason: String) -> void:
    push_error(reason)
    quit(1)
func verify() -> void:
    checkpoint()
    saved(simulation_path)
    await create_timer(0.1).timeout
    checkpoint()
    saved(simulation_path)
    if "fail" in OS.get_cmdline_user_args():
        return fail("deliberate clock failure")
    await process_frame
    print("PASS clock fixture")
    quit(0)
"#,
        false,
    )
    .await?;
    let mut spec =
        ProjectSpec::observe("Clock probe", "Preserve both results from an observed test");
    for (arg, expected) in [("pass", 0), ("fail", 1)] {
        let name = format!("case-clock-observer-{arg}");
        let check = Check {
            repo: "clock".into(),
            name: name.clone(),
            visual: false,
            capture_after_stdout: None,
            expected_stdout: None,
            argv: [
                "godot",
                "--headless",
                "--path",
                ".",
                "--script",
                "res://observe.gd",
                "--",
                arg,
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        };
        spec.checks = vec![check.clone()];
        let Reply::Check {
            code,
            stdout,
            stderr,
            truncated,
        } = vm.check(&spec, &check).await?
        else {
            bail!("expected Godot response")
        };
        println!("Observed {arg} exit {code}: {stdout} {stderr}");
        assert_eq!(code, expected);
        assert!(stdout.matches("KITHRAIL_CLOCK ").count() == 1 && !truncated);
        assert_eq!(
            validate(&name, code, truncated, &stdout, &stderr).is_ok(),
            expected == 0
        );
        assert_eq!(stderr.contains("deliberate clock failure"), expected == 1);
    }
    // A simple inherited driver fails in a real 3D physics space. The
    // measurements must be available without changing the parent's exit.
    vm.seed(
        "clock/test_gameplay.gd",
        br#"extends Node
var game: Node3D
func child(parent: Node, label: String, node: Node) -> void:
    node.name = label
    parent.add_child(node)
func _ready() -> void:
    game = Node3D.new()
    add_child(game)
    var play := Node3D.new()
    child(game, "Play",play)
    child(play,"Camera",Camera3D.new())
    child(play,"Player",CharacterBody3D.new())
    var tables := Node3D.new()
    child(play,"Worktables",tables)
    var table := Node3D.new()
    table.position = Vector3(0,0,-2)
    table.set_meta("table_id","demo")
    child(tables,"Fixture",table)
    var ui := Node.new()
    child(game,"UI",ui)
    child(ui,"WorldHud",Control.new())
    await get_tree().physics_frame
    stop("Targeted worktable hint is missing from the HUD")
func stop(reason: String) -> void:
    push_error(reason)
    get_tree().quit(1)
"#,
        false,
    )
    .await?;
    vm.seed(
        "clock/kithrail-entry.gd",
        include_bytes!("../../../../scripts/guest-entry.gd"),
        false,
    )
    .await?;
    vm.seed(
        "clock/entry-test.gd",
        br#"extends SceneTree
func _initialize() -> void:
    root.add_child.call_deferred(preload("res://kithrail-entry.gd").new())
"#,
        false,
    )
    .await?;
    let entry = Check {
        name: "case-entry-observer".into(),
        repo: "clock".into(),
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: [
            "godot",
            "--headless",
            "--path",
            ".",
            "--quit-after",
            "45",
            "--script",
            "res://entry-test.gd",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    };
    spec.checks = vec![entry.clone()];
    let Reply::Check {
        code,
        stdout,
        stderr,
        truncated,
    } = vm.check(&spec, &entry).await?
    else {
        bail!("missing entry probe")
    };
    println!("Observed worktable exit {code}: {stdout} {stderr}");
    assert_eq!(code, 1);
    assert!(stderr.contains("Targeted worktable hint is missing from the HUD") && !truncated);
    let record = stdout
        .lines()
        .find_map(|line| line.strip_prefix("KITHRAIL_TABLE "))
        .context("missing worktable measurements")?;
    let metrics: serde_json::Value = serde_json::from_str(record)?;
    assert_eq!(metrics["has_id"], true);
    assert_eq!(metrics["obstructed"], false);
    assert!(
        metrics["meters"]
            .as_f64()
            .is_some_and(|x| (2.21..2.23).contains(&x))
    );
    assert!(
        metrics["aim"]
            .as_f64()
            .is_some_and(|x| (0.89..0.91).contains(&x))
    );
    assert!(validate(&entry.name, code, truncated, &stdout, &stderr).is_err());
    worktable::fixture(&mut vm).await?;
    // Exercise the same graphical command with a disposable two-color test.
    let fixture = r#"set -euo pipefail
scratch="$TMPDIR/gameplay"
mkdir -p "$scratch/project"
godot="$GODOT"
appearance_data="$scratch/title-data"
cp project.godot "$scratch/project/"
cat > "$scratch/project/verify_shell.gd" <<'GDSCRIPT'
extends SceneTree
func _initialize() -> void:
    run.call_deferred()
func run() -> void:
    var layer := ColorRect.new()
    layer.size = Vector2(300,200)
    layer.color = Color.BLUE
    root.add_child(layer)
    await RenderingServer.frame_post_draw
    var image := root.get_texture().get_image()
    if image.save_png(OS.get_cmdline_user_args()[1].path_join("title.png")) != OK:
        quit(1)
        return
    print("PASS native logo sequence fixture")
    quit(0)
GDSCRIPT
"#;
    let visual = Check {
        repo: "clock".into(),
        name: "case-title".into(),
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec!["bash".into(), "-ec".into(), format!("{fixture}{TITLE}")],
    };
    spec.checks = vec![visual.clone()];
    let Reply::Check {
        code,
        stdout,
        stderr,
        truncated,
    } = vm.check(&spec, &visual).await?
    else {
        bail!("expected Godot response")
    };
    println!("Observed graphical exit {code}: {stdout} {stderr}");
    validate(&visual.name, code, truncated, &stdout, &stderr)?;
    let destination = scratch.path().join("frame.png");
    save_title(&mut vm, &destination).await?;
    let saved = std::fs::read(&destination)?;
    assert!(save_title(&mut vm, &destination).await.is_err());
    assert_eq!(std::fs::read(&destination)?, saved);

    // Exercise the pilot's real observer and capture broker with a small
    // fixture. The yellow cover stays up beyond the usual capture delay.
    let pilot: ProjectSpec =
        serde_json::from_str(include_str!("../../../../examples/game-pilot.json"))?;
    let mut visual = pilot
        .checks
        .into_iter()
        .find(|c| c.name == "visual")
        .unwrap();
    visual.repo = "clock".into();
    let setup = Check {
        name: "stage".into(),
        repo: "clock".into(),
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
        argv: vec!["bash".into(), "-ec".into(), DISPLAY_FIXTURE.into()],
    };
    spec.toolchains
        .insert("display".into(), "xvfb-software".into());
    spec.checks = vec![setup, visual];
    let proof = vm.reports(&spec, "scene").await?;
    for report in &proof {
        println!(
            "Menu fixture {} exit {}: {} {}",
            report.check, report.status, report.stdout, report.stderr
        );
        report.verify(&spec, "scene")?;
    }
    assert!(proof[1].stdout.contains("200/200 tiles"));
    assert!(proof[1].millis >= 7000);
    let mut reader = png::Decoder::new(std::io::Cursor::new(proof[1].review_png()?)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels)?;
    let blue = pixels
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|p| p[2] > 190 && p[0] < 65)
        .count();
    assert!(blue > 165_000, "menu never replaced the launch cover");
    vm.finish().await
}
