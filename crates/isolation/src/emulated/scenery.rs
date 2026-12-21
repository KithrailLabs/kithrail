//! A diagnostic for a mismatch on the pinned game revision. This test
//! never changes a project spec used by the daemon or any host checkout.
use super::*;
use kithrail_project::{ChangeSet, Edit, Proposal};

pub(super) const PATH: &str = "rust/game/tests/engine/verify_devices.gd";
const TASK: &str = "exercise-all-scenery-presets";
fn assertion() -> String {
    let expected = FAILURE.trim_start_matches("ERROR: ");
    format!(r#"    check(settings.get_node("DistanceSlider").tick_count==7,"{expected}")"#)
}

// The labels belong to the private project. Take them from the exact
// authorized source revision. No second copy of the project catalog ships.
fn labels(source: &str) -> Result<String> {
    let prefix = "pub const DISTANCE_NAMES: [&str; ";
    let mut declarations = source.match_indices(prefix);
    let index = declarations.next().context("Missing preset declaration")?.0;
    ensure!(
        declarations.next().is_none(),
        "Ambiguous preset declarations"
    );
    let body = &source[index + prefix.len()..];
    let (length, body) = body
        .split_once("] = [")
        .context("Expected a literal list")?;
    let count: usize = length.parse()?;
    ensure!((2..=64).contains(&count), "Invalid preset count");
    let (body, _) = body
        .split_once("];")
        .context("Missing end of preset list")?;
    let mut names = Vec::new();
    for entry in body.trim().trim_end_matches(',').split(',') {
        let label = entry
            .trim()
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .context("Expected a plain label")?;
        ensure!(
            (1..=80).contains(&label.len())
                && !label.trim().is_empty()
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '.'))
                && !names.contains(&label),
            "Unsafe or repeated preset label"
        );
        names.push(label);
    }
    ensure!(
        names.len() == count,
        "Preset count does not match the declaration"
    );
    Ok(serde_json::to_string(&names)?)
}

const AFTER: &str = r#"    var scenery_slider: HSlider = settings.get_node("DistanceSlider")
    var scenery_menu: OptionButton = settings.get_node("Distance")
    var scenery_names := __PRESETS__
    var preset_count := scenery_names.size()
    check(scenery_menu.item_count == preset_count, "Unexpected scenery preset count")
    check(scenery_slider.tick_count == preset_count and scenery_slider.min_value == 0 and scenery_slider.max_value == preset_count - 1 and scenery_slider.step == 1, "Scenery slider range and ticks must match the presets")
    var previous_scenery := scenery_slider.value
    for preset in range(preset_count):
        scenery_slider.value = preset
        check(scenery_menu.selected == preset, "Scenery preset %d was not selected" % preset)
        if preset < scenery_menu.item_count:
            var preset_label := scenery_menu.get_item_text(preset)
            check(preset_label.get_slice("    ", 0) == scenery_names[preset], "Wrong scenery preset at %d" % preset)
            check(settings.get_node("DistanceValue").text == preset_label, "Scenery label did not follow preset %d" % preset)
    scenery_slider.value = previous_scenery"#;

fn propose(input: &str, catalog: &str) -> Result<String> {
    let before = assertion();
    ensure!(
        input.lines().filter(|line| *line == before).count() == 1
            && input.matches(&before).count() == 1,
        "the pinned scenery assertion has changed"
    );
    Ok(input.replacen(&before, &AFTER.replace("__PRESETS__", &labels(catalog)?), 1))
}

pub(super) async fn apply(session: &mut Session, tree: &Tree) -> Result<()> {
    let repo = &tree.spec.repos[0];
    ensure!(
        repo.name == "game.godot" && repo.writable == [PATH],
        "expected one editable fixture"
    );
    let name = format!("{}/{PATH}", repo.name);
    let bytes = tree.reader().read(&name).await?;
    let prefix = format!("{}/rust/shared/", repo.name);
    let mut matching = tree.files.keys().filter(|key| {
        key.strip_prefix(&prefix)
            .and_then(|path| path.strip_suffix("-core/src/geography/terrain.rs"))
            .is_some_and(|stem| !stem.is_empty() && !stem.contains('/'))
    });
    let path = matching.next().context("Missing reviewed terrain module")?;
    ensure!(
        matching.next().is_none() && tree.files[path].size <= 2 * 1024 * 1024,
        "Expected one small terrain module"
    );
    let catalog = tree.reader().read(path).await?;
    let proposal = Proposal {
        summary: "Exercise the committed scenery presets, slider limits, menu selection and displayed labels.".into(),
        edits: vec![Edit {
            repo: repo.name.clone(), path: PATH.into(), content: propose(std::str::from_utf8(&bytes)?,std::str::from_utf8(&catalog)?)?,
            remove:false,
        }],
    };
    let cs = ChangeSet::create(tree, TASK, proposal)?;
    ensure!(
        cs.changes.len() == 1 && cs.changes[0].destination() == name,
        "unexpected scope"
    );
    session.apply(tree, TASK, &cs).await?;
    println!(
        "Unpublished diagnostic proposal {} · {}",
        kithrail_core::digest(&cs),
        cs.summary
    );
    Ok(())
}

pub(super) const FAILURE: &str = "ERROR: Scenery slider lost its seven presets";
pub(super) const SUCCESS: &str = "PASS device-local controller and keyboard remapping";
pub(super) fn check_script(profile: &str) -> String {
    format!(
        r#"cp {PATH} "$TMPDIR/kithrail-launch/"
godot --headless --path "$TMPDIR/kithrail-launch" --log-file "$TMPDIR/{profile}.log" --script res://verify_devices.gd -- "$TMPDIR/{profile}" --timeout"#
    )
}

pub(super) const FLOOR_ERROR: &str = "ERROR: Spawn collision did not become available";

/// Only used after a failure has already blocked this run. A separate player
/// profile measures the same 30 second deadline and, on failure, records how
/// much longer the floor took to appear. This does not replace either check.
pub(super) fn timing_script() -> String {
    format!(
        r#"python3 -B - "$TMPDIR/kithrail-launch/measure_spawn.gd" <<'PY'
import sys
from pathlib import Path
script = Path("{PATH}").read_text()
start = "    deadline=Time.get_ticks_msec()+30000"
stop = '    check(player.is_on_floor(),"Spawn collision did not become available")'
if script.count(start) != 1 or script.count(stop) != 1:
    raise SystemExit("The pinned spawn fixture changed")
script = script.replace(start, "    var started_on := Time.get_ticks_msec()\n" + start)
script = script.replace(stop, stop + '''
    print("Spawn floor by original deadline=", player.is_on_floor(), " elapsed_ms=", Time.get_ticks_msec()-started_on)
    if not player.is_on_floor():
        while not player.is_on_floor() and Time.get_ticks_msec()-started_on<90000: await physics_frame
        print("Late floor=", player.is_on_floor(), " elapsed_ms=", Time.get_ticks_msec()-started_on)
''')
Path(sys.argv[1]).write_text(script)
PY
godot --headless --path "$TMPDIR/kithrail-launch" --log-file "$TMPDIR/timing.log" --script res://measure_spawn.gd -- "$TMPDIR/timing" --timeout"#
    )
}

pub(super) fn validate(
    name: &str,
    status: i32,
    stdout: &str,
    stderr: &str,
    truncated: bool,
) -> Result<()> {
    ensure!(!truncated, "incomplete diagnostic output");
    let output = format!("{stdout}\n{stderr}");
    let errors = output
        .lines()
        .filter(|line| line.contains("ERROR:"))
        .collect::<Vec<_>>();
    match name {
        "original-devices" => ensure!(
            status == 1
                && errors.len() == 1
                && errors[0].trim() == FAILURE
                && !output.contains(SUCCESS),
            "expected exactly the pinned scenery failure"
        ),
        "proposed-devices" => ensure!(
            status == 0 && errors.is_empty() && output.contains(SUCCESS),
            "device check did not pass cleanly"
        ),
        _ => bail!("unknown scenery comparison"),
    }
    Ok(())
}

#[test]
fn requires_the_known_baseline_and_a_clean_followup() -> Result<()> {
    let original = format!("before\n{}\nafter\n", assertion());
    let example = r#"pub const DISTANCE_NAMES: [&str; 2] = ["Near", "Far",];"#;
    let proposed = propose(&original, example)?;
    assert_eq!(
        proposed,
        format!(
            "before\n{}\nafter\n",
            AFTER.replace("__PRESETS__", r#"["Near","Far"]"#)
        )
    );
    assert!(propose(&proposed, example).is_err());
    assert!(propose(&original.repeat(2), example).is_err());
    for invalid in [
        example.repeat(2),
        example.replace("Far", "Near"),
        example.replace("Far", "$node"),
        example.replace("2]", "3]"),
        example.replace("Far", ""),
        example.replace("Near", "\"injected"),
    ] {
        assert!(propose(&original, &invalid).is_err());
    }
    validate("original-devices", 1, "", FAILURE, false)?;
    validate("proposed-devices", 0, SUCCESS, "", false)?;
    for (name, status, out, err, truncated) in [
        ("original-devices", 0, SUCCESS, "", false),
        ("original-devices", 1, "", "ERROR: another error", false),
        ("original-devices", 1, "ERROR: other", FAILURE, false),
        ("original-devices", 1, FLOOR_ERROR, FAILURE, false),
        ("proposed-devices", 0, SUCCESS, FLOOR_ERROR, false),
        ("proposed-devices", 0, SUCCESS, FAILURE, false),
        ("proposed-devices", 0, "", "", false),
        ("proposed-devices", 0, SUCCESS, "", true),
    ] {
        assert!(validate(name, status, out, err, truncated).is_err());
    }
    Ok(())
}
