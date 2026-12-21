# Test-only observer. Inherit the pinned game driver so every action,
# assertion and failure code stays with the game's own test.
extends "res://test_gameplay.gd"

func stop(reason: String) -> void:
    if reason == "Targeted worktable hint is missing from the HUD" and is_instance_valid(game):
        observe_table()
    super.stop(reason)

func observe_table() -> void:
    var tables := game.get_node("Play/Worktables") as Node3D
    var player := game.get_node("Play/Player") as CharacterBody3D
    var camera := game.get_node("Play/Camera") as Camera3D
    var hud := game.get_node("UI/WorldHud") as Control
    if tables.get_child_count() != 1 or player == null or camera == null or hud == null:
        print("KITHRAIL_TABLE missing the expected scene nodes")
        return
    var table := tables.get_child(0) as Node3D
    # Mirror reachable_table() for this exact game revision. These are
    # observations at the assertion, not a replacement pass condition.
    var point := table.global_position + Vector3.UP * 0.96
    var eye := camera.global_position
    var ray := point - eye
    var query := PhysicsRayQueryParameters3D.create(eye, point, 7, [player.get_rid()])
    var hit := player.get_world_3d().direct_space_state.intersect_ray(query)
    var collider := hit.get("collider") as Node
    print("KITHRAIL_TABLE ", JSON.stringify({
        "meters": point.distance_to(player.global_position),
        "aim": -camera.global_basis.z.dot(ray.normalized()),
        "ray_squared": ray.length_squared(),
        "obstructed": not hit.is_empty() and (collider == null or not table.is_ancestor_of(collider)),
        "collider": str(collider.get_path()) if collider != null else "",
        "has_id": table.has_meta("table_id"),
        "hud_visible": hud.is_visible_in_tree(),
        "has_hint": str(hud.get("accessibility_description")).contains("Manage Worktable parts")
    }))
