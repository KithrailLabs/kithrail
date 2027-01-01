"""The installation check may use synthetic profiles, never synthetic idle permission."""
import argparse
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock, call, patch

import verify_install


class TrialActivity(unittest.TestCase):
    def test_original_schema_for_direct_and_rolling_upgrades(self):
        for release, schema in [(0, 3), (1, 4), (13, 4), (14, 5), (15, 6), (16, 7)]:
            with self.subTest(release=release):
                self.assertEqual(verify_install.profile_schema(f"0.1.{release}"), schema)

    @patch("verify_install.wait_for_capacity")
    def test_interrupted_hardware_check_requires_cleanup_and_a_fresh_capacity_window(self, wait):
        command = ["daemon", "check-guest"]
        hold = subprocess.CalledProcessError(1, command, stderr="Error: Hardware test interrupted · CPU limit\n")
        activity = Mock()
        activity.attach_mock(wait, "wait")
        activity.output.side_effect = [hold, '{"boot_millis":[41,40]}']
        result = verify_install.hardware_diagnostic(None, "guest", command, activity.output, activity.cleanup)
        self.assertEqual(result, {"boot_millis": [41, 40]})
        self.assertEqual(activity.mock_calls, [
            call.wait(None, diagnostic="guest"), call.output(command, timeout=240, stderr=subprocess.PIPE),
            call.cleanup(), call.wait(None, diagnostic="guest"),
            call.output(command, timeout=240, stderr=subprocess.PIPE)])
        activity.output.side_effect = hold
        activity.cleanup.side_effect = RuntimeError("guest still present")
        with self.assertRaisesRegex(RuntimeError, "guest still present"):
            verify_install.hardware_diagnostic(None, "guest", command, activity.output, activity.cleanup)
        self.assertEqual(activity.output.call_count, 3)

    @patch("verify_install.wait_for_capacity")
    @patch("verify_install.sys.stderr")
    def test_hardware_retry_is_bounded_and_refuses_other_failures(self, stderr, wait):
        cpu = "Error: Hardware test unavailable · CPU limit"
        command = ["daemon", "check-graphics"]
        for reason, stdout, code, calls in [
            (cpu, "", 1, 3), ("Error: Cancelled", "", 1, 1), (cpu+"\nError: changed image", "", 1, 1),
            (cpu, "partial", 1, 1), (cpu, "", -9, 1), ("Error: Hardware test interrupted · battery", "", 1, 1)
        ]:
            with self.subTest(reason=reason, stdout=stdout, code=code):
                output = Mock(side_effect=subprocess.CalledProcessError(code, command, output=stdout, stderr=reason))
                cleanup = Mock()
                with self.assertRaises(subprocess.CalledProcessError):
                    verify_install.hardware_diagnostic(None, "graphics", command, output, cleanup)
                self.assertEqual(output.call_count, calls)
                self.assertEqual(cleanup.call_count, calls-1)

    @patch("sys.platform", "linux")
    @patch.dict(os.environ, {"XDG_SESSION_ID": "c41", "UNRELATED_FLAG": "omit"}, clear=True)
    @patch("verify_install.subprocess.check_output")
    def test_linux_draft_checks_own_login_before_passing_only_its_id(self, output):
        # Stop at the package preflight, before any daemon or profile exists.
        output.side_effect = [b"Id=c41\n", RuntimeError("probe complete")]
        with self.assertRaisesRegex(RuntimeError, "probe complete"):
            verify_install.verify(Path("kit"), Path("private"), False, True, False)
        probe, preflight = output.call_args_list
        self.assertEqual(probe.args[0], ["/usr/bin/loginctl", "show-session", "self", "-p", "Id"])
        self.assertEqual(probe.kwargs["env"], {})
        self.assertEqual(probe.kwargs["timeout"], 2)
        self.assertEqual(preflight.kwargs["env"]["XDG_SESSION_ID"], "c41")
        self.assertNotIn("UNRELATED_FLAG", preflight.kwargs["env"])

    @patch("sys.platform", "linux")
    @patch("verify_install.subprocess.check_output")
    def test_linux_draft_needs_a_matching_session_without_foreground_permission(self, output):
        for session in (None, "", "-bad", "x" * 65, "c41\n", "c/41"):
            with self.subTest(session=session), patch.dict(os.environ,
                    {} if session is None else {"XDG_SESSION_ID": session}, clear=True):
                with self.assertRaisesRegex(RuntimeError, "omit --draft"):
                    verify_install.draft_session(True, False)
        output.assert_not_called()
        with patch.dict(os.environ, {"XDG_SESSION_ID": "c41"}, clear=True):
            for reply in (b"", b"Id=c42\n", b"Id=c41\nId=c42\n", FileNotFoundError(),
                          subprocess.TimeoutExpired("loginctl", 2), subprocess.CalledProcessError(1, "loginctl")):
                with self.subTest(reply=reply):
                    output.side_effect = [reply]
                    with self.assertRaisesRegex(RuntimeError, "current login") as error:
                        verify_install.draft_session(True, False)
                    self.assertNotIn("c41", str(error.exception))

    @patch.dict(os.environ, {"XDG_SESSION_ID": "c41"}, clear=True)
    @patch("verify_install.subprocess.check_output")
    def test_no_session_lookup_or_passthrough_without_linux_idle_draft(self, output):
        for system, draft, active in [("linux", False, False), ("linux", True, True),
                                      ("darwin", True, False)]:
            with self.subTest(system=system, draft=draft, active=active), patch("sys.platform", system):
                self.assertEqual(verify_install.draft_session(draft, active), {})
        output.assert_not_called()

    def test_wallet_free_work_never_enables_rewards_even_briefly(self):
        fresh = dict(rewards={"state": "unanswered"}, device={"id": "test"}, network=True,
                     accounts=[], jobs=[], projects=[], contribution={"enabled": False})
        current = fresh.copy()
        actions = []

        def rpc(op, request=None):
            if op == "status":
                return current.copy()
            self.assertEqual(op, "rewards")
            actions.append(request["action"])
            if request["action"] == "disable":
                current["rewards"] = {"state": "disabled"}
            return current["rewards"]

        for update in [dict(accounts=["account"]), dict(jobs=["job"]), dict(projects=["mine"]),
                       dict(contribution={"enabled": True}), dict(rewards={"state": "paired"})]:
            with self.assertRaises(RuntimeError):
                verify_install.verify_reward_choice(dict(fresh, **update), rpc, decline_only=True)
        self.assertEqual(actions, [])
        verify_install.verify_reward_choice(fresh, rpc, decline_only=True)
        self.assertEqual(actions, ["status", "disable", "status"])
        verify_install.verify_wallet_free(current)
        for state in [{}, {"state": "enabled"}, {"state": "disabled", "extra": True}]:
            with self.assertRaises(RuntimeError):
                verify_install.verify_wallet_free(dict(current, rewards=state))

    def test_reward_check_grants_no_work_or_wallet(self):
        initial = dict(rewards={"state": "unanswered"}, device={"id": "local"},
                       accounts=[], jobs=[], projects=[], network=False, contribution={"enabled": False})
        def exercise(change):
            current = initial.copy()
            actions = []
            def rpc(op, request=None):
                if op == "status":
                    return dict(current, **change if current["rewards"]["state"] == "enabled" else {})
                self.assertEqual(op, "rewards")
                actions.append(request["action"])
                if actions[-1] != "status":
                    current["rewards"] = {"state": actions[-1]+"d"}
                return current["rewards"]

            verify_install.verify_reward_choice(initial, rpc)
            self.assertEqual(actions, ["status", "enable", "disable", "status"])
            self.assertEqual(current["rewards"], {"state": "disabled"})

        exercise({})
        for change in (dict(network=True), dict(accounts=["account"]), dict(jobs=["job"]),
                       dict(contribution={"enabled": True}), dict(rewards={"state": "paired"})):
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                exercise(change)
        for preselected in ("enabled", "disabled", "paired"):
            with self.subTest(preselected=preselected), self.assertRaises(RuntimeError):
                verify_install.verify_reward_choice(dict(initial, rewards={"state": preselected}), None)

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
