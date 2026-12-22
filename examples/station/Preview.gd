extends SceneTree

# Runs only in the isolated receiving fixture. Import the actual exported
# GLB, without .import sidecars or a host editor cache.
func _initialize() -> void:
    var state := GLTFState.new()
    var doc := GLTFDocument.new()
    var glb := FileAccess.get_file_as_bytes("res://assets/shared/world/props/kithrail-station/asset.glb")
    if doc.append_from_buffer(glb, "", state) != OK:
        quit(1)
        return
    var shelter := doc.generate_scene(state)
    if not shelter or state.get_meshes().size() != 1:
        quit(2)
        return
    var world := Node3D.new()
    root.add_child(world)
    world.add_child(shelter)
    var env := Environment.new()
    env.background_mode = Environment.BG_COLOR
    env.background_color = Color("#bccfd0")
    env.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
    env.ambient_light_color = Color("#dddff4")
    env.ambient_light_energy = 0.45
    var ground := MeshInstance3D.new()
    var plane := PlaneMesh.new()
    plane.size = Vector2(32,32)
    ground.mesh = plane
    var grass := StandardMaterial3D.new()
    grass.albedo_color = Color("#85aa93")
    ground.material_override = grass
    world.add_child(ground)
    var light := DirectionalLight3D.new()
    light.rotation_degrees = Vector3(-53,-31,0)
    light.shadow_enabled = true
    light.light_energy = 0.57
    world.add_child(light)
    var camera := Camera3D.new()
    camera.environment = env
    camera.projection = Camera3D.PROJECTION_ORTHOGONAL
    camera.size = 5.6
    world.add_child(camera)
    camera.look_at_from_position(Vector3(6,5.8,10),Vector3(0,1.42,0),Vector3.UP)
    camera.current = true
    _signal_rendered.call_deferred()

func _signal_rendered() -> void:
    # On a cold software renderer the splash screen may still be visible
    # during scene setup. Allow a complete frame to be presented first.
    await RenderingServer.frame_post_draw
    await RenderingServer.frame_post_draw
    print("Bayline Shelter loaded from the receiving project")
