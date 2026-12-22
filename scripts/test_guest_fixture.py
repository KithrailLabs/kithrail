"""Check the offline x86 fixture launcher without starting an emulator."""
import io
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import test_game_worker as runner


class GuestFixture(unittest.TestCase):
    def test_boot_errors_survive_a_long_backtrace_without_the_boot_key(self):
        with tempfile.TemporaryDirectory() as scratch:
            log=Path(scratch)/"console.log"
            log.write_text("Command line: quiet kithrail.key=private\nkithrail.key=private\n"
                           "mount failed\nCall Trace:\n" + "stack\n"*700)
            text=runner.diagnostics(log)
            self.assertIn("mount failed",text)
            self.assertNotIn("private",text)
            self.assertNotIn("stack",text)

    def test_blender_needs_the_pinned_tools_and_display_even_without_saving_an_image(self):
        tools = dict(blender="5.1.2", godot="4.7.2-standard", display="xvfb-software")
        base = dict(arch="x86_64", source_layer=1, display_cue=1, toolchains=tools)
        runner.require_compatible(base, "blender", None)
        for key in ("arch", "source_layer", "display_cue", "toolchains"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                runner.require_compatible({**base, key: None}, "blender", None)
        for tool in tools:
            with self.subTest(tool=tool), self.assertRaisesRegex(ValueError, tool):
                runner.require_compatible({**base, "toolchains": {**tools, tool: "other"}}, "blender", None)
        runner.require_compatible({**base, "toolchains": {}}, "index", None)

    def test_zero_selected_tests_or_wrong_suite_cannot_pass(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            receipt = root / "verified-suite"
            with self.assertRaises(RuntimeError):
                runner.verify_completion(root, "blender")
            receipt.write_bytes(b"blender")
            runner.verify_completion(root, "blender")
            for suite in ("probe", "game", "blender\n"):
                with self.assertRaises(RuntimeError):
                    runner.verify_completion(root, suite)
            receipt.rename(root / "stale")
            receipt.symlink_to("stale")
            with self.assertRaises(RuntimeError):
                runner.verify_completion(root, "blender")

    def test_public_blender_check_excludes_pilot_paths_and_selects_one_test(self):
        with tempfile.TemporaryDirectory() as scratch, patch.dict(os.environ, {
            "CARGO_TARGET_DIR": scratch, "KITHRAIL_PILOT": "private",
            "KITHRAIL_PILOT_SPEC": "private", "KITHRAIL_TEST_CAPTURE": "old.png",
        }):
            args = ["guest", "--cache", scratch, "--image", scratch, "--bridge", scratch]

            def cargo(cmd, *, env, **_):
                self.assertIn("emulated::blender::station_roundtrip", cmd)
                self.assertIn("--exact", cmd)
                self.assertNotIn("emulated::pinned_game", cmd)
                for key in ("KITHRAIL_PILOT", "KITHRAIL_PILOT_SPEC", "KITHRAIL_TEST_CAPTURE"):
                    self.assertNotIn(key, env)
                (Path(env["KITHRAIL_GAME_PROBE"]) / "verified-suite").write_bytes(b"blender")

            with patch.object(runner, "prepare"), patch("shutil.which", return_value="qemu"), \
                    patch("subprocess.run", side_effect=cargo) as run, patch("sys.stderr", io.StringIO()):
                with patch("sys.argv", args + ["--suite", "blender"]):
                    runner.main()
                run.assert_called_once()
                for invalid in (["--suite", "probe"], ["--suite", "blender", "--repositories", scratch]):
                    with patch("sys.argv", args + invalid), self.assertRaises(SystemExit):
                        runner.main()
                run.assert_called_once()
