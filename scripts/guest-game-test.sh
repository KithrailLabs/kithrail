#!/bin/sh
# Only used in scripts/test_x86_boot.py in a second disposable offline VM.
set -eu
test "$(id -u)" = 1000
test ! -e /sys/class/net/eth0
echo 'Checking native Linux game dependencies'
git --version
jq --version
test "$(printf '%s' '{"files":{"approved":1}}' | jq '.files | length')" = 1
printf 'abc' > source.txt
cp --reflink=auto source.txt staged.txt
test "$(sha256sum -b < staged.txt | cut -d' ' -f1)" = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
bash --version | head -1
python3 --version
rustc -Vv
cargo -V
gcc --version | head -1
godot --version
blender --version | head -1
test "$(rustc -V | cut -d' ' -f2)" = 1.99.1
godot --version | grep '^4.7.2.stable\.'
echo 'Compiling and loading a native Rust extension'
mkdir -p example/src
cd example
cat > Cargo.toml <<'END'
[package]
name = "probe"
version = "1.0.0"
edition = "2024"
[lib]
crate-type = ["cdylib"]
END
cat > src/lib.rs <<'END'
#[unsafe(no_mangle)]
pub extern "C" fn station_count() -> u32 { 17 }
END
cargo build --offline --jobs 1
test -s target/debug/libprobe.so
cat > check.c <<'END'
#include <dlfcn.h>
#include <stdio.h>
int main(void) {
    void *lib=dlopen("target/debug/libprobe.so",RTLD_NOW);
    if (!lib) { puts(dlerror()); return 1; }
    unsigned int (*count)(void)=dlsym(lib,"station_count");
    if (!count || count()!=17) return 2;
    puts("Loaded libprobe.so and verified result");
    return 0;
}
END
cc check.c -o check -ldl
./check
echo 'Building a mesh with isolated Blender'
blender --background --factory-startup --disable-autoexec --threads 1 --python-exit-code 3 \
  --python-expr 'import bpy; assert bpy.app.version[:3]==(5,1,2); bpy.ops.wm.read_factory_settings(use_empty=True); bpy.ops.mesh.primitive_cube_add(); bpy.ops.export_scene.gltf(filepath="/work/platform.glb",export_format="GLB"); print("Exported platform")'
test -s /work/platform.glb
echo 'Importing the Blender mesh in Godot'
mkdir /work/scene
cp /work/platform.glb /work/scene/
cat > /work/scene/project.godot <<'END'
config_version=5
[application]
config/name="Isolated station"
[rendering]
renderer/rendering_method="gl_compatibility"
END
cat > /work/scene/check.gd <<'END'
extends SceneTree
func _init():
    var asset = load("res://platform.glb") as PackedScene
    if not asset:
        quit(3)
        return
    var station = asset.instantiate()
    if not station or station.find_children("*", "MeshInstance3D", true, false).is_empty():
        quit(4)
        return
    print("Godot loaded the Blender mesh")
    station.free()
    quit(0)
END
godot --headless --path /work/scene --import
godot --headless --path /work/scene --script res://check.gd
