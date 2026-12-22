"""Exercise the immutable development compiler without running guest programs."""
import json
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from devkit import LOCK, compiler_driver, compiler_file, prepare
import game_tools


class GuestCompiler(unittest.TestCase):
    def test_render_only_inventory_has_no_compiler_or_header_downloads(self):
        for arch in ("aarch64", "x86_64"):
            with self.subTest(arch=arch), patch.object(game_tools, "get", return_value=Path("checked")):
                runtime = game_tools.fetch(arch, Path("cache"), True, runtime_only=True)
                self.assertTrue({"godot", "libc6", "libx11-6", "libgl1"} <= runtime.keys())
                self.assertNotIn("blender", runtime)
                self.assertFalse(any(k.endswith(("-dev", "-x86-64-linux-gnu")) for k in runtime))
                build = game_tools.fetch(arch, Path("cache"), True)
                self.assertTrue(runtime.keys() <= build.keys())
                if arch == "x86_64":
                    extra = game_tools.fetch(arch, Path("cache"), True, True, runtime_only=True)
                    self.assertEqual(extra.keys(), runtime.keys() | {"blender"})
                    self.assertTrue({"gcc-14-x86-64-linux-gnu", "libssl-dev", "rustc"} <= build.keys() - runtime.keys())
                else:
                    with self.assertRaises(ValueError):
                        game_tools.fetch(arch, Path("cache"), True, True, runtime_only=True)

    def test_script_tools_use_only_the_requested_package_sets(self):
        display = json.loads(LOCK.with_name("display-lock.json").read_bytes())
        for arch, data in json.loads(LOCK.read_bytes()).items():
            for graphical in (False, True):
                with (self.subTest(arch=arch, display=graphical),
                      tempfile.TemporaryDirectory() as folder, patch("devkit.get") as fetch,
                      patch("devkit.alpine"), patch("devkit.rust") as rust):
                    root = Path(folder)
                    args = SimpleNamespace(arch=arch, game=False, display=graphical, cache=root,
                                           offline=True, root=root)
                    tools = prepare(args, scripts_only=True)
                    packages = {p["name"]:p for p in data["alpine"]}
                    if graphical:
                        packages.update({p["name"]:p for p in display[arch]})
                        self.assertEqual(tools.pop("display"), "xvfb-software")
                    self.assertEqual(set(tools), {"git", "make", "bash", "python3"})
                    self.assertEqual(json.loads((root/"share/devkit.json").read_bytes()),
                                     {"alpine": list(packages.values())})
                    self.assertEqual([call.args[2:] for call in fetch.call_args_list],
                                     [(p["sha256"], p["bytes"], True) for p in packages.values()])
                    rust.assert_not_called()

    def test_toolchain_closure_is_pinned_for_each_architecture(self):
        display = json.loads(LOCK.with_name("display-lock.json").read_bytes())
        for arch, data in json.loads(LOCK.read_bytes()).items():
            packages = {p["name"]: p for p in data["native"]}
            self.assertEqual(len(packages), len(data["native"]))
            self.assertTrue({"gcc", "binutils", "musl-dev", "openssl-dev", "openssl-libs-static"} <= packages.keys())
            crypto = next(p for p in data["alpine"] if p["name"] == "libcrypto3")
            for name in ("openssl-dev", "openssl-libs-static"):
                self.assertEqual(packages[name]["version"], crypto["version"])
                self.assertEqual(packages[name]["aports"], crypto["aports"])
            self.assertFalse(packages.keys() & {p["name"] for p in data["alpine"]})
            for pin in packages.values():
                self.assertRegex(pin["sha256"], r"^[a-f0-9]{64}$")
                self.assertGreater(pin["bytes"], 0)
            for pin in display[arch]:
                if pin["name"] in packages:
                    self.assertEqual(pin["sha256"], packages[pin["name"]]["sha256"])

    def test_static_development_libraries_are_isolated_from_the_guest_loader(self):
        for arch in ["aarch64", "x86_64"]:
            self.assertEqual(compiler_file("openssl-dev", arch, "include/openssl/ssl.h"),
                             "openssl/include/openssl/ssl.h")
            self.assertEqual(compiler_file("openssl-libs-static", arch, "lib/libcrypto.a"),
                             "openssl/lib/libcrypto.a")
            self.assertIsNone(compiler_file("openssl-dev", arch, "lib/libcrypto.so"))
            self.assertIsNone(compiler_file("openssl-libs-static", arch, "bin/openssl"))
        gnu=json.loads(LOCK.with_name("game-lock.json").read_bytes())["x86_64"]["packages"]
        versions={p["package"]:p["version"] for p in gnu}
        self.assertEqual(versions["libssl-dev"], versions["libssl3t64"])

    def test_compiler_does_not_replace_the_loader_or_import_another_architecture(self):
        self.assertIsNone(compiler_file("musl-dev", "aarch64", "lib/libc.so"))
        self.assertIsNone(compiler_file("gcc", "aarch64", "bin/cc"))
        self.assertIsNone(compiler_file("gcc", "aarch64", "lib/bfd-plugins/liblto_plugin.so"))
        self.assertIsNone(compiler_file("binutils", "aarch64", "x86_64-alpine-linux-musl/bin/ld"))
        self.assertIsNone(compiler_file("binutils", "aarch64", "aarch64-alpine-linux-musl/bin/../ld"))
        for arch in ("aarch64", "x86_64"):
            path = arch + "-alpine-linux-musl/bin/ar"
            self.assertEqual(compiler_file("binutils", arch, path), "bin/ar")
            self.assertEqual(compiler_file("musl-dev", arch, "include/stdint.h"), "include/stdint.h")

    def test_missing_tools_fail_before_creating_a_driver(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            (root / "bin").mkdir()
            (root / "include").mkdir()
            for tool in ("aarch64-alpine-linux-musl-gcc", "ar", "as", "ld", "ranlib"):
                (root / "bin" / tool).touch()
            with self.assertRaisesRegex(ValueError, "Missing libc headers"):
                compiler_driver(root, "aarch64")
            self.assertFalse((root / "bin/cc").exists())
            (root / "include/stdint.h").touch()
            compiler_driver(root, "aarch64")
            self.assertEqual((root / "bin/cc").readlink(), Path("gcc"))
            driver = (root / "bin/gcc").read_text()
            self.assertIn('exec /opt/tools/bin/aarch64-alpine-linux-musl-gcc "$@"', driver)
            self.assertNotIn(str(root), driver)
            with self.assertRaises(FileExistsError):
                compiler_driver(root, "aarch64")
