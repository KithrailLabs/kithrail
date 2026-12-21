# Guest-only comparison. Leave the game's original launch, physics,
# assertions, movement solver and interaction radius in charge.
extends "res://test_gameplay.gd"

var measured_approach := false

func aim_camera(yaw: float, pitch: float) -> void:
    await super.aim_camera(yaw, pitch)
    if measured_approach:
        return
    var tables := game.get_node_or_null("Play/Worktables") as Node3D
    if tables == null or tables.get_child_count() != 1:
        return
    measured_approach = true
    var player := game.get_node("Play/Player") as CharacterBody3D
    var camera := game.get_node("Play/Camera") as Camera3D
    var table := tables.get_child(0) as Node3D
    var point := table.global_position + Vector3.UP * 0.96
    var distance_before := point.distance_to(player.global_position)
    var frames := 0
    if distance_before > 2.5:
        # Placement accepts a longer ray. After aiming, walk forward for
        # at most 45 physics frames. Don't move the table or warp the player.
        Input.action_press("move_forward")
        while point.distance_to(player.global_position) > 2.30 and frames < 45:
            await get_tree().physics_frame
            frames += 1
        Input.action_release("move_forward")
        for tick in 3:
            await get_tree().physics_frame
        var toward := (point - camera.global_position).normalized()
        await super.aim_camera(atan2(-toward.x, -toward.z), asin(clampf(toward.y, -1, 1)))
    print("KITHRAIL_APPROACH ", JSON.stringify({
        "before": distance_before,
        "after": point.distance_to(player.global_position),
        "frames": frames,
        "released": not Input.is_action_pressed("move_forward"),
        "stationary": point.is_equal_approx(table.global_position + Vector3.UP * 0.96)
    }))
