//! Read-only gameplay comparison on the pinned test. No changes to Tools,
//! game logic, project acceptance policy or published candidate evidence.
use super::*;

const WALK: &str = include_str!("../../../../scripts/guest-approach.gd");
const MARKER: &str = "KITHRAIL_APPROACH ";
const SUCCESS: &str =
    "PASS: created, explored, gathered, crafted, saved and reopened a native world";

pub(super) fn append(add: &mut impl FnMut(&str, &str)) {
    add("case-entry-observer", &cases::observed_entry());
    for profile in ["first", "second"] {
        add(
            &format!("case-table-approach-{profile}"),
            &cases::entry(profile, WALK),
        );
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Walk {
    before: f64,
    after: f64,
    frames: u64,
    released: bool,
    stationary: bool,
}

pub(super) fn validate(out: &str, err: &str) -> Result<()> {
    ensure!(
        out.matches(MARKER).count() == 1 && !err.contains(MARKER),
        "expected one worktable approach measurement"
    );
    let sample = out
        .lines()
        .find_map(|line| line.strip_prefix(MARKER))
        .context("invalid worktable approach marker")?;
    let walk: Walk = serde_json::from_str(sample)?;
    ensure!(
        walk.stationary
            && walk.released
            && walk.before > 0.0
            && walk.after > 0.0
            && walk.after <= 2.5
            && if walk.before > 2.5 {
                (1..=45).contains(&walk.frames)
            } else {
                walk.frames == 0 && (walk.before - walk.after).abs() < 0.001
            },
        "invalid movement or interaction point still out of reach"
    );
    ensure!(
        out.lines().any(|line| line == SUCCESS),
        "missing game completion marker"
    );
    Ok(())
}

#[test]
fn a_walk_requires_reach_and_a_complete_save_cycle() -> Result<()> {
    let mut commands = vec![];
    append(&mut |name, script| commands.push((name.to_owned(), script.to_owned())));
    assert_eq!(commands.len(), 3);
    assert!(!commands[0].1.contains(WALK));
    for (command, profile) in commands[1..].iter().zip(["first", "second"]) {
        assert!(command.1.contains(WALK));
        assert!(
            command
                .1
                .contains(&format!(r#"scratch="$scratch-{profile}""#))
        );
    }
    let sample = r#"KITHRAIL_APPROACH {"before":2.602,"after":2.25,"frames":6,"released":true,"stationary":true}"#;
    let report = format!("{sample}\n{SUCCESS}");
    let name = &commands[1].0;
    cases::validate(name, 0, false, &report, "")?;
    for bad in [
        sample.to_owned(),
        report.replace("2.25", "2.501"),
        report.replace(":6,", ":46,"),
        report.replace(":6,", ":0,"),
        report.replace("true", "false"),
        report.replace(SUCCESS, "PASS an unrelated check"),
        report.repeat(2),
    ] {
        assert!(cases::validate(name, 0, false, &bad, "").is_err());
    }
    assert!(cases::validate(name, 1, false, &report, "").is_err());
    assert!(cases::validate(name, 0, false, &report, sample).is_err());
    Ok(())
}

// A deterministic physics input fixture runs inside a disposable guest.
// The real driver adds no motion itself. If the game ignores the input or
// fails its next assertion, the comparison must still fail.
pub(super) async fn fixture(vm: &mut Session) -> Result<()> {
    vm.seed("approach/project.godot", b"config_version=5\n", false)
        .await?;
    vm.seed("approach/walk.gd", WALK.as_bytes(), false).await?;
    vm.seed(
        "approach/start.gd",
        br#"extends SceneTree
func _initialize() -> void:
    root.add_child.call_deferred(preload("res://walk.gd").new())
"#,
        false,
    )
    .await?;
    vm.seed("approach/test_gameplay.gd", br#"extends Node
var game: Node3D
var player: CharacterBody3D
var mode: String

func add(parent: Node, label: String, node: Node) -> void:
    node.name = label
    parent.add_child(node)

func _ready() -> void:
    mode = OS.get_cmdline_user_args()[0]
    InputMap.add_action("move_forward")
    game = Node3D.new()
    add_child(game)
    var play := Node3D.new()
    add(game, "Play", play)
    add(play, "Camera", Camera3D.new())
    player = CharacterBody3D.new()
    add(play, "Player", player)
    var tables := Node3D.new()
    add(play, "Worktables", tables)
    var table := Node3D.new()
    table.position = Vector3(0, 0, -2.0 if mode == "near" else -2.42)
    add(tables, "Table", table)
    await get_tree().physics_frame
    await aim_camera(0., 0.)
    if Input.is_action_pressed("move_forward") or mode == "fault" or player.global_position.distance_to(table.global_position + Vector3.UP * 0.96) > 2.5:
        push_error("deliberate entry failure")
        get_tree().quit(1)
        return
    print("PASS: created, explored, gathered, crafted, saved and reopened a native world")
    get_tree().quit(0)

func _physics_process(_delta: float) -> void:
    if mode != "blocked" and Input.is_action_pressed("move_forward"):
        player.position.z -= 0.05

func aim_camera(_yaw: float, _pitch: float) -> void:
    await get_tree().physics_frame
"#, false).await?;
    for (arg, succeeds) in [
        ("near", true),
        ("walk", true),
        ("blocked", false),
        ("fault", false),
    ] {
        let check = Check {
            name: format!("case-table-approach-{arg}"),
            repo: "approach".into(),
            visual: false,
            capture_after_stdout: None,
            expected_stdout: None,
            argv: [
                "godot",
                "--headless",
                "--path",
                ".",
                "--fixed-fps",
                "50",
                "--quit-after",
                "120",
                "--script",
                "res://start.gd",
                "--",
                arg,
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        };
        let mut spec = ProjectSpec::observe(
            "Worktable",
            "Compare reaching the table with standing still",
        );
        spec.checks.push(check.clone());
        let Reply::Check {
            code,
            stdout,
            stderr,
            truncated,
        } = vm.check(&spec, &check).await?
        else {
            bail!("missing movement probe")
        };
        println!("Worktable {arg} exit {code}: {stdout} {stderr}");
        assert!(stdout.contains(MARKER) && !truncated);
        assert_eq!(stderr.contains("deliberate entry failure"), !succeeds);
        assert_eq!(code, if succeeds { 0 } else { 1 });
        assert_eq!(
            cases::validate(&check.name, code, truncated, &stdout, &stderr).is_ok(),
            succeeds
        );
    }
    Ok(())
}
