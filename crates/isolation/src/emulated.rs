//! Test-only transport. It cannot be selected by the daemon, scheduler, or
//! desktop. The guest uses the release worker with a read-only init overlay.
mod blender;
mod cases;
mod scenery;
mod worktable;
use super::*;
use kithrail_project::{Roots, Tree};

fn variable(key: &str) -> Result<PathBuf> {
    let path = PathBuf::from(std::env::var_os(key).with_context(|| format!("missing {key}"))?);
    ensure!(
        path.is_absolute()
            && path.to_str().is_some()
            && !path.as_os_str().as_encoded_bytes().contains(&b','),
        "expected a simple, absolute test path"
    );
    Ok(path)
}
// On rare TCG starts Linux stalls during early clock calibration. Never
// repeat a request, accept a partial greeting, or extend a suite's deadline.
fn retry_clock_stall(console: &Path, first: bool, greeting: &[u8]) -> bool {
    if !first || !greeting.is_empty() {
        return false;
    }
    const LIMIT: u64 = 16 * 1024;
    let Ok(file) = std::fs::File::open(console) else {
        return false;
    };
    let mut log = String::new();
    if !matches!(file.take(LIMIT + 1).read_to_string(&mut log), Ok(n) if n as u64 <= LIMIT) {
        return false;
    }
    let mut lines = log.lines().rev();
    lines.next() == Some("[    0.000000] tsc: No reference (HPET/PMTIMER) available")
        && lines.next() == Some("[    0.000000] tsc: Unable to calibrate against PIT")
}

#[test]
fn retry_only_a_confirmed_pre_channel_clock_stall_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let console = dir.path().join("console.log");
    let stall = "[    0.000000] tsc: Unable to calibrate against PIT\r\n\
                 [    0.000000] tsc: No reference (HPET/PMTIMER) available\r\n";
    assert!(!retry_clock_stall(&console, true, b""));
    std::fs::write(&console, format!("earlycon\r\n{stall}"))?;
    assert!(retry_clock_stall(&console, true, b""));
    assert!(!retry_clock_stall(&console, false, b""));
    assert!(!retry_clock_stall(&console, true, b"\0"));
    assert!(!retry_clock_stall(&console, true, b"KITHRAIL"));
    for other in [
        stall.lines().last().unwrap().to_owned(),
        format!("{stall}kernel panic\n"),
        stall.replace("0.000000", "1.000000"),
        format!("{}\n{stall}", "x".repeat(16 * 1024)),
    ] {
        std::fs::write(&console, other)?;
        assert!(!retry_clock_stall(&console, true, b""));
    }
    Ok(())
}

async fn boot(suite: &str) -> Result<Session> {
    if let Some(session) = boot_once(suite, true).await? {
        return Ok(session);
    }
    eprintln!(
        "TCG stalled during clock calibration before the fixture greeting. Starting one fresh guest."
    );
    boot_once(suite, false)
        .await?
        .context("guest did not start")
}

async fn boot_once(suite: &str, first: bool) -> Result<Option<Session>> {
    let work = variable("KITHRAIL_GAME_PROBE")?;
    let console = work.join("console.log");
    let tools = variable("KITHRAIL_X86_TOOLS")?;
    let dir = tempfile::Builder::new().prefix("tcg-").tempdir_in(&work)?;
    let guard = lifecycle::guard(dir.path())?;
    let disk = dir.path().join("work.raw");
    let (disk_mib, memory_mib, seconds) = match suite {
        "probe" => (512, 1024, 240),
        "blender" => (512, 1536, 900),
        "index" => (1024, 1536, 1200),
        "native" => (4096, 5632, 16200),
        "game" => (3072, 4096, 10800),
        "scenery" | "menu" | "menu-entry" | "worktable" => (8192, 5632, 14400),
        "gameplay" | "scenery-gameplay" | "gameplay-cases" | "all" => (9216, 5632, 28800),
        _ => bail!("unknown suite"),
    };
    // Limit the sparse disk and check the system drive before starting it.
    ensure!(
        free_mib(&work)? >= disk_mib + 2048,
        "insufficient space for this game test"
    );
    std::fs::File::create_new(&disk)?.set_len(disk_mib * 1048576)?;
    let key: [u8; 32] = rand::random();
    // The standalone asset test uses one Blender thread and runs each
    // stage sequentially. It does not need a second emulated CPU.
    let cpus = if suite == "blender" { "1" } else { "2" };
    let mut proc=Command::new(variable("KITHRAIL_QEMU")?).env_clear().env("HOME",dir.path())
        .current_dir(dir.path()).kill_on_drop(true)
        .args(["-machine","microvm,acpi=on,auto-kernel-cmdline=on","-accel","tcg","-cpu","max","-smp",cpus,
            "-m",&memory_mib.to_string(),"-no-reboot","-display","none","-nodefaults","-nic","none","-monitor","none"])
        .arg("-serial").arg(format!("file:{}",console.display()))
        .arg("-kernel").arg(work.join("vmlinuz-virt"))
        .arg("-initrd").arg(work.join("boot.gz"))
        .arg("-append").arg(format!("console=ttyS0 earlycon=uart,io,0x3f8,115200 loglevel=6 panic=1 random.trust_cpu=on pci=off ipv6.disable=1 rdinit=/test-init kithrail.key={} kithrail.pids=512 kithrail.layer=1",hex::encode(key)))
        .args(["-drive","file=work.raw,if=none,format=raw,id=private","-device","virtio-blk-device,drive=private"])
        .arg("-drive").arg(format!("file={},if=none,format=raw,id=tools,readonly=on",tools.display()))
        .args(["-device","virtio-blk-device,drive=tools","-chardev","stdio,id=worker,signal=off","-device","virtio-serial-device",
               "-device","virtserialport,chardev=worker,name=fixture,nr=1"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?;
    const GREETING: &[u8] = b"KITHRAIL-TCG-1\n";
    let mut ready = Vec::with_capacity(GREETING.len());
    let mut relay = proc
        .stdout
        .as_mut()
        .context("missing fixture output")?
        .take(GREETING.len() as u64);
    match tokio::time::timeout(Duration::from_secs(150), relay.read_to_end(&mut ready)).await {
        Ok(result) => {
            result?;
        }
        Err(_) => {
            proc.kill().await.context("reaping timed-out test guest")?;
            if retry_clock_stall(&console, first, &ready) {
                std::fs::rename(&console, work.join("clock-stall.log"))?;
                return Ok(None);
            }
            bail!("guest boot timed out before opening the fixture channel");
        }
    }
    ensure!(ready == GREETING, "wrong fixture relay");
    println!("Fixture channel ready");
    let mut session = Session {
        inspected: false,
        protection: None,
        layered: true,
        source: None,
        input: proc.stdin.take().context("missing fixture input")?,
        proc,
        key,
        seq: 0,
        deadline: Instant::now() + Duration::from_secs(seconds),
        transfers: TransferMeter::new(64 * 1024 * 1048576u64),
        cancel: CancellationToken::new(),
        _guard: guard,
        _volume: dir,
    };
    let hello = session.send(Request::Hello).await?;
    ensure!(
        matches!(hello,Reply::Hello{os,arch,uid:1000} if os=="linux" && arch=="x86_64"),
        "unexpected worker"
    );
    println!("Guest architecture and identity verified");
    Ok(Some(session))
}

fn save_capture(path: &Path, image: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(image)?;
    file.sync_all()?;
    Ok(())
}

// A missing Cargo filter also exits successfully. The launcher checks for
// this private host-side receipt after the test has verified every report.
fn completed(suite: &str) -> Result<()> {
    use std::io::Write;
    let file = variable("KITHRAIL_GAME_PROBE")?.join("verified-suite");
    std::fs::File::create_new(file)?.write_all(suite.as_bytes())?;
    Ok(())
}

fn capture_path(suite: &str) -> Result<Option<PathBuf>> {
    let capture = std::env::var_os("KITHRAIL_TEST_CAPTURE")
        .map(|_| variable("KITHRAIL_TEST_CAPTURE"))
        .transpose()?;
    if let Some(path) = &capture {
        ensure!(
            !matches!(suite, "game" | "index")
                && !path.try_exists()?
                && !path.is_symlink()
                && path.parent()
                    == path
                        .parent()
                        .map(Path::canonicalize)
                        .transpose()?
                        .as_deref()
                && path.extension().is_some_and(|s| s == "png")
                && path
                    .parent()
                    .context("capture directory")?
                    .canonicalize()?
                    .starts_with(std::env::temp_dir().canonicalize()?),
            "choose a new capture in the test temporary directory"
        );
    }
    Ok(capture)
}

#[tokio::test]
#[ignore = "run scripts/test_game_worker.py with a verified x86-64 pilot layer"]
async fn pinned_game() -> Result<()> {
    let suite = std::env::var("KITHRAIL_X86_SUITE")?;
    let parent = variable("KITHRAIL_PILOT")?;
    let capture = capture_path(&suite)?;
    let pilot: ProjectSpec = kithrail_project::Preset::GamePilot.reviewed_pilot()?;
    let mut game = pilot.repos[1].clone();
    let diagnostic = matches!(suite.as_str(), "scenery" | "scenery-gameplay");
    if suite == "gameplay-cases" {
        println!("Independent diagnostics only. Every failed case remains blocking.");
    }
    if diagnostic {
        ensure!(
            kithrail_project::editable(&pilot, &game, scenery::PATH),
            "pilot excludes this proposal"
        );
        game.writable = vec![scenery::PATH.into()];
    } else {
        game.writable.clear();
    }
    game.generated.clear();
    let roots = Roots::from([(game.name.clone(), parent.join(&game.name))]);
    let mut spec = ProjectSpec::observe(
        "Emulator test",
        "Verify pinned native scripts in a private guest",
    );
    // Use the pilot's production metadata provisioning. A local checkout
    // never enters the guest, only the pinned commit and tree objects.
    ensure!(
        pilot.git_metadata.contains(&game.name),
        "pilot Git metadata grant missing"
    );
    spec.git_metadata.insert(game.name.clone());
    spec.repos.push(game);
    // Keep the 30-second movement assertion intact on slower emulators.
    // This changes only the guest's compiler optimization, never game time.
    let opt = if std::env::var_os("KITHRAIL_X86_OPTIMIZE").as_deref()
        == Some(std::ffi::OsStr::new("1"))
    {
        1
    } else {
        0
    };
    println!("Emulated release build at optimization level {opt}, LTO disabled");
    let environment = format!(
        "set -eu; export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR=/work/.home/target CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_OPT_LEVEL={opt} CARGO_PROFILE_RELEASE_CODEGEN_UNITS=256;"
    );
    let mut add = |name: &str, script: &str| {
        let cmd = format!("{environment} {script}");
        spec.checks.push(Check {
            name: name.into(),
            repo: "game.godot".into(),
            visual: false,
            capture_after_stdout: None,
            expected_stdout: None,
            argv: vec!["bash".into(), "-ec".into(), cmd],
        })
    };
    add(
        "probe",
        r#"test "$(id -u)" = 1000
test ! -d /sys/class/net/eth0
test "$(jq .export_version shared-export.json)" = 1
cmp <(printf ok) <(printf ok)
test -f Tools/build_rust_host.sh
test -f rust/game/Cargo.lock
test -n "$(git rev-parse --verify HEAD)"
test -z "$(git remote)"
git ls-files --error-unmatch Tests/WorldExperience/VisualRuntime/VisualRuntime.csproj >/dev/null
test -f Tests/WorldExperience/VisualRuntime/VisualRuntime.csproj
test ! -e Tests/WorldExperience/VisualRuntime/Assets
test ! -L Tests/WorldExperience/VisualRuntime/Assets
cp --reflink=auto Tools/verify_shared_export.sh ../verify.sh
cmp Tools/verify_shared_export.sh ../verify.sh
sha256sum -b < ../verify.sh
jq '.files | length' shared-export.json
rustc --version
godot --version
df -h /work"#,
    );
    add(
        "loopback",
        concat!(
            "python3 -B - <<'PY'\n",
            include_str!("../../../scripts/guest-loopback-test.py"),
            "\nPY"
        ),
    );
    if suite == "gameplay-cases" {
        add("build", "bash Tools/build_rust_host.sh");
        cases::append(&mut add, capture.is_some());
    } else if suite == "worktable" {
        ensure!(capture.is_none(), "the worktable comparison is headless");
        add("build", "bash Tools/build_rust_host.sh");
        add(
            "stage-display",
            r#"bash Tools/stage_rust_game.sh "$TMPDIR/kithrail-launch""#,
        );
        worktable::append(&mut add);
    } else if diagnostic {
        add("build", "bash Tools/build_rust_host.sh");
        if suite == "scenery" {
            add(
                "stage-display",
                r#"bash Tools/stage_rust_game.sh "$TMPDIR/kithrail-launch""#,
            );
            add("original-devices", &scenery::check_script("original"));
            add("proposed-devices", &scenery::check_script("proposed"));
            add("spawn-timing", &scenery::timing_script());
        } else {
            add(
                "proposed-play",
                "bash Tools/test_gameplay.sh --already-built",
            );
        }
    } else if matches!(suite.as_str(), "menu" | "menu-entry") {
        ensure!(
            capture.is_some(),
            "choose a destination for the rendered menu"
        );
        add("build", "bash Tools/build_rust_host.sh");
    } else if suite == "index" {
        add(
            "regression",
            "cd rust; cargo run --offline --locked --manifest-path regression/Cargo.toml",
        );
    } else if suite != "probe" {
        // Use a common build directory across commands. The controlled
        // release-profile overrides make emulation practical. Never use
        // this run to qualify optimized binaries or measure gameplay speed.
        if suite != "game" {
            add(
                "shared-tests",
                r#"set -- rust/shared/*-core/Cargo.toml
test "$#" = 1 && test -f "$1" || exit 1
cargo test --offline --locked --manifest-path "$1" --quiet"#,
            );
        }
        add(
            "game-tests",
            "cargo test --offline --locked --manifest-path rust/game/Cargo.toml --lib --test settlement_policy",
        );
        if suite != "game" {
            add("build", "bash Tools/build_rust_host.sh");
        }
        if suite == "native" || suite == "all" {
            add("host", "bash Tools/test_rust_host.sh");
        }
        if suite == "gameplay" || suite == "all" {
            add("play", "bash Tools/test_gameplay.sh --already-built");
        }
    }
    if capture.is_some() && suite != "gameplay-cases" {
        if suite == "probe" {
            add("stage-display", DISPLAY_FIXTURE);
        } else if suite != "scenery" {
            add(
                "stage-display",
                r#"bash Tools/stage_rust_game.sh "$TMPDIR/kithrail-launch""#,
            );
        }
        if suite == "menu-entry" {
            add("case-entry-observer", &cases::observed_entry());
        }
        spec.toolchains
            .insert("display".into(), "xvfb-software".into());
        let mut render = pilot
            .checks
            .iter()
            .find(|c| c.visual && c.name == "visual" && c.repo == "game.godot")
            .context("missing pilot visual check")?
            .clone();
        render.name = "render".into();
        ensure!(
            render.capture_after_stdout.as_deref() == Some("Game menu ready"),
            "expected a menu-specific visual check"
        );
        spec.checks.push(render);
    }
    spec.check()?;
    let tree = Tree::open(&spec, &roots, 16 * 1024 * 1048576u64).await?;
    println!(
        "Booting x86 test for {} pinned files ({} bytes)",
        tree.files.len(),
        tree.total
    );
    let mut session = boot(&suite).await?;
    session.materialize(&tree).await?;
    assert_eq!(session.source_stats(), Some((0, 0)));
    let mut failures = vec![];
    let mut comparisons = vec![];
    let mut measure_floor = false;
    for c in &spec.checks {
        if c.name == "spawn-timing" && !measure_floor {
            continue;
        }
        let start = Instant::now();
        println!("Running {}", c.name);
        if c.visual {
            let mut render = spec.clone();
            render.checks = vec![c.clone()];
            let report = session
                .reports(&render, "x86-test")
                .await?
                .pop()
                .context("missing visual evidence")?;
            println!(
                "Display after {:?}, status {}\n{}\n{}",
                start.elapsed(),
                report.status,
                report.stdout,
                report.stderr
            );
            report.verify(&render, "x86-test")?;
            let image = report.review_png()?;
            save_capture(capture.as_ref().context("missing capture path")?, &image)?;
            if suite == "probe" {
                ensure!(
                    report.stdout.to_ascii_lowercase().contains("llvmpipe"),
                    "expected software rendering"
                );
                let mut reader = png::Decoder::new(std::io::Cursor::new(&image)).read_info()?;
                let mut pixels = vec![0; reader.output_buffer_size().context("image size")?];
                let info = reader.next_frame(&mut pixels)?;
                ensure!(
                    (info.width, info.height, info.color_type) == (1024, 640, png::ColorType::Rgb),
                    "expected an RGB Xvfb capture"
                );
                for (half, color) in [[51u8, 102, 204], [204, 102, 51]].iter().enumerate() {
                    let count = pixels
                        .as_chunks::<{ 3 * 1024 }>()
                        .0
                        .iter()
                        .skip(half * 320)
                        .take(320)
                        .flat_map(|row| row.as_chunks::<3>().0.iter())
                        .filter(|p| p.iter().zip(color).all(|(a, b)| a.abs_diff(*b) <= 3))
                        .count();
                    println!("Observed {count} pixels near {color:?} in half {half}");
                    ensure!(
                        count > 165_000,
                        "Godot loaded but the expected scene was not visible"
                    );
                }
            }
            println!(
                "Recorded {}-byte {} display capture",
                image.len(),
                if suite == "probe" {
                    "fixture"
                } else {
                    "game launch"
                }
            );
            continue;
        }
        if matches!(c.name.as_str(), "proposed-devices" | "proposed-play") {
            ensure!(
                diagnostic && failures.is_empty(),
                "proposal requires a verified environment"
            );
            scenery::apply(&mut session, &tree).await?;
        }
        let Reply::Check {
            code,
            stdout,
            stderr,
            truncated,
        } = session.check(&spec, c).await?
        else {
            bail!("missing check reply")
        };
        println!(
            "{} exited {code} in {:?}, source reads {:?}\n{stdout}\n{stderr}",
            c.name,
            start.elapsed(),
            session.source_stats()
        );
        if matches!(
            suite.as_str(),
            "gameplay-cases" | "menu-entry" | "worktable"
        ) && c.name.starts_with("case-")
        {
            let mut result = cases::validate(&c.name, code, truncated, &stdout, &stderr);
            if c.name == "case-title" {
                let path = capture.as_ref().context("missing menu diagnostic path")?;
                // Keep a partial result for diagnosis even if the game test failed.
                if let Err(error) = cases::save_title(&mut session, path).await {
                    println!("Missing title diagnostic: {error:#}");
                    result = result.and(Err(error));
                }
            }
            if let Err(error) = result {
                println!("Blocked {}: {error}", c.name);
                failures.push(&c.name);
            }
            continue;
        }
        if matches!(c.name.as_str(), "original-devices" | "proposed-devices") {
            if let Err(err) = scenery::validate(&c.name, code, &stdout, &stderr, truncated) {
                // Finish collecting the independently staged proposal and
                // capture even if the baseline reveals an additional issue.
                println!("Blocked comparison {}: {err:#}", c.name);
                comparisons.push(&c.name);
                measure_floor |=
                    stderr.contains(scenery::FLOOR_ERROR) || stdout.contains(scenery::FLOOR_ERROR);
            }
            continue;
        }
        if code != 0 || truncated {
            failures.push(&c.name);
            if matches!(
                c.name.as_str(),
                "build" | "probe" | "loopback" | "stage-display" | "stage-cases"
            ) {
                break;
            }
        }
        if c.name == "probe" {
            ensure!(
                stdout.contains("4.7.2.stable") && stdout.contains("rustc 1.99.1"),
                "tool versions changed"
            )
        }
    }
    session.send(Request::Finish).await?;
    let _ = session.proc.kill().await;
    failures.extend(comparisons);
    ensure!(failures.is_empty(), "failed game checks {failures:?}");
    completed(&suite)
}

const DISPLAY_FIXTURE: &str = r#"
folder="$TMPDIR/kithrail-launch"
mkdir -p "$folder/scenes/rust"
cat > "$folder/project.godot" <<'END_SETTINGS'
config_version=5
[application]
config/name="Game"
run/main_scene="res://scenes/rust/Launch.tscn"
[display]
window/size/viewport_width=800
window/size/viewport_height=480
[rendering]
renderer/rendering_method="gl_compatibility"
END_SETTINGS
cat > "$folder/fixture.gd" <<'END_SCRIPT'
extends Node
var coverage_ready := false
var loaded_tiles := 0
var expected_tiles := 200
func _ready() -> void:
    await get_tree().create_timer(4.5).timeout
    var game := get_node("../..")
    loaded_tiles = expected_tiles
    coverage_ready = true
    game.get_node("Startup/Cover").hide()
    var music := game.get_node("MenuMusic") as AudioStreamPlayer
    music.stream = AudioStreamGenerator.new()
    music.play()
END_SCRIPT
cat > "$folder/scenes/rust/Launch.tscn" <<'END_SCENE'
[gd_scene format=3]

[ext_resource type="Script" path="res://fixture.gd" id="1"]

[node name="Display" type="Node2D"]

[node name="Upper" type="ColorRect" parent="."]
offset_right = 800.0
offset_bottom = 240.0
color = Color(0.2, 0.4, 0.8, 1)

[node name="Lower" type="ColorRect" parent="."]
offset_top = 240.0
offset_right = 800.0
offset_bottom = 480.0
color = Color(0.8, 0.4, 0.2, 1)

[node name="Scene" type="Node" parent="."]

[node name="Game" type="Node" parent="Scene"]

[node name="UI" type="Node" parent="Scene/Game"]

[node name="Backdrop" type="Node" parent="Scene/Game/UI"]
script = ExtResource("1")

[node name="Menu" type="Control" parent="Scene/Game/UI"]

[node name="Rows" type="Control" parent="Scene/Game/UI/Menu"]

[node name="Play" type="Control" parent="Scene/Game/UI/Menu/Rows"]

[node name="MenuMusic" type="AudioStreamPlayer" parent="Scene/Game"]

[node name="Startup" type="Node" parent="Scene/Game"]

[node name="Cover" type="ColorRect" parent="Scene/Game/Startup"]
offset_right = 800.0
offset_bottom = 240.0
color = Color(0.8, 0.8, 0.2, 1)
END_SCENE
godot --path "$folder" --headless --import
"#;
