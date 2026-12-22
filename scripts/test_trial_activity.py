"""The installation check may use synthetic profiles, never synthetic idle permission."""
import argparse
import unittest
from unittest.mock import patch

import verify_install


class TrialActivity(unittest.TestCase):
    def test_enrollment_keeps_idle_default_on_both_launch_paths(self):
        for headless in ([], ["--headless"]):
            for active in ([], ["--while-active"]):
                with self.subTest(headless=headless, active=active):
                    args = ["verify_install.py", "unused", "--draft", *headless, *active]
                    with patch("sys.argv", args), patch.object(verify_install, "verify") as runner:
                        verify_install.main()
                    self.assertEqual(runner.call_args.kwargs["while_active"], bool(active))
                    self.assertEqual(runner.call_args.args[2], not headless)
                    cmd = verify_install.draft_enrollment("daemon", "project", "pin", bool(active))
                    self.assertEqual(cmd.count("--while-active"), len(active))
                    self.assertIn("--validate", cmd)

    def test_no_resource_limit_changes_even_with_active_permission(self):
        before = dict(enabled=False, idle_seconds=600, allow_battery=False, headless=False,
                      max_cpu_percent=85, max_gpu_percent=85, max_celsius=85, slots=1)
        for active in (False, True):
            allowed = dict(before, enabled=True, idle_seconds=0 if active else 600)
            verify_install.verify_limits(before, allowed, active)
            for change in [dict(allow_battery=True), dict(headless=True), dict(max_cpu_percent=100),
                           dict(max_gpu_percent=100), dict(max_celsius=97), dict(slots=2),
                           dict(idle_seconds=1)]:
                with self.subTest(change=change, active=active), self.assertRaises(RuntimeError):
                    verify_install.verify_limits(before, dict(allowed, **change), active)
        with self.assertRaises(RuntimeError):
            verify_install.verify_limits(before, dict(before, enabled=True, idle_seconds=0), False)

    def test_activity_switch_never_implied_by_another_option(self):
        parser = argparse.ArgumentParser()
        verify_install.add_activity_option(parser)
        self.assertFalse(parser.parse_args([]).while_active)
        self.assertTrue(parser.parse_args(["--while-active"]).while_active)

    def test_graphics_check_does_not_grant_work(self):
        for mode in ("godot", "blender"):
            args = ["verify_install.py", "unused", "--headless", "--graphics", mode]
            with patch("sys.argv", args), patch.object(verify_install, "verify") as runner:
                verify_install.main()
            self.assertFalse(any(runner.call_args.args[2:8]))
            self.assertFalse(runner.call_args.kwargs["while_active"])
            self.assertEqual(runner.call_args.kwargs["graphics"], mode)

    def test_graphics_evidence_requires_the_requested_comparison(self):
        frame = dict(arch="x86_64", memory_mib=1536, disk_mib=256, triangles=1380, colors=9,
                     roof_pixels=59900, wall_pixels=44681, changed_pixels=None, png_blake3="a"*64)
        verify_install.verify_graphics(frame, "x86_64", False)
        for pixels in (0, 655):
            verify_install.verify_graphics(dict(frame, changed_pixels=pixels), "x86_64", True)
        for change in (dict(changed_pixels=False), dict(changed_pixels=None),
                       dict(changed_pixels=656), dict(changed_pixels=-1), dict(preview="data"),
                       dict(arch="aarch64"), dict(png_blake3=10**63), dict(colors=8),
                       dict(triangles=0), dict(roof_pixels=10000), dict(wall_pixels=6000),
                       dict(memory_mib=1537), dict(disk_mib=257)):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                before = dict(frame, changed_pixels=0)
                verify_install.verify_graphics(dict(before, **change), "x86_64", True)
        with self.assertRaises(RuntimeError):
            verify_install.verify_graphics(dict(frame, changed_pixels=0), "x86_64", False)


if __name__ == "__main__":
    unittest.main()
