"""Run inside the offline Blender test guest on Kithrail's own shelter."""
from pathlib import Path
import os
import bpy

if not bpy.app.background or bpy.app.version != (5, 1, 2) or os.getuid() != 1000:
    raise RuntimeError("Expected Blender 5.1.2 as the unprivileged guest user")


def inspect(path):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    if bpy.ops.import_scene.gltf(filepath=str(path)) != {"FINISHED"}:
        raise RuntimeError("GLB import failed")
    objects = [obj for obj in bpy.context.scene.objects if obj.type == "MESH"]
    if len(objects) != 1:
        raise RuntimeError("Expected one shelter")
    obj = objects[0]
    mesh = obj.data
    mesh.calc_loop_triangles()
    # Compare world space at 0.01 mm. Material slot and triangle order may
    # change, but winding, positions and face colors must survive export.
    points = [tuple(round(coord * 100000) for coord in obj.matrix_world @ vertex.co)
              for vertex in mesh.vertices]
    faces = []
    for tri in mesh.loop_triangles:
        vertices = tuple(points[index] for index in tri.vertices)
        ordered = min(vertices[i:] + vertices[:i] for i in range(3))
        rgba = mesh.materials[tri.material_index].diffuse_color
        faces.append((ordered, tuple(round(value * 255) for value in rgba)))
    if not faces:
        raise RuntimeError("No triangles")
    return sorted(faces)


source = Path("original.glb").resolve(strict=True)
target = source.parent / "assets/shared/world/props/kithrail-station/asset.glb"
target.parent.mkdir(parents=True)
initial = inspect(source)
if bpy.ops.export_scene.gltf(filepath=str(target), export_format="GLB") != {"FINISHED"}:
    raise RuntimeError("GLB export failed")
if not 0 < target.stat().st_size <= 4 * 1024 * 1024 or inspect(target) != initial:
    raise RuntimeError("The exported shelter differs from the original")
print("Shelter round trip", len(initial), len({color for _, color in initial}), flush=True)
