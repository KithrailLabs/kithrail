"""Offline fixtures only. No Git, daemon, virtual display or app is started."""
from contextlib import nullcontext, redirect_stderr, redirect_stdout
import importlib.util
import io
import json
import os
from pathlib import Path
import signal
import stat
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch


spec = importlib.util.spec_from_file_location("hosted_desktop", Path(__file__).with_name("hosted-desktop.py"))
trial = importlib.util.module_from_spec(spec)
spec.loader.exec_module(trial)
PUSH = dict(GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted", RUNNER_OS="Linux",
            GITHUB_REPOSITORY="KithrailLabs/kithrail", GITHUB_EVENT_NAME="push",
            GITHUB_REF="refs/heads/ci/native-builds", GITHUB_SHA="a" * 40,
            GITHUB_RUN_ID="12", GITHUB_RUN_ATTEMPT="1", GITHUB_WORKSPACE=str(trial.ROOT),
            RUNNER_ARCH="X64", RUSTUP_TOOLCHAIN="stable-x86_64-unknown-linux-gnu")
DEVICE = dict(id="1" * 64, encryption="2" * 64, endpoint="3" * 64)
IDLE = dict(device=DEVICE, network=False, peers={}, accounts={}, bindings=[], projects=[], jobs=[],
            rewards={"state": "unanswered"}, contribution={"enabled": False})


class HostedDesktop(unittest.TestCase):
    def test_reconnect_precedes_both_target_cleanups(self):
        # The Firecracker job frees target/ for the tool image on the CI
        # branch. The later inference worker always starts with a clean tree.
        steps = (trial.ROOT / ".github/workflows/build.yml").read_text().split("      - name: ")
        names = [block.splitlines()[0] for block in steps]
        reconnect = [i for i, step in enumerate(steps) if "run: python3 -IB .github/hosted-desktop.py" in step]
        self.assertEqual(len(reconnect), 1)
        self.assertLess(names.index("Build daemon and desktop with embedded dashboard"), reconnect[0])
        for cleanup in ("Test private Firecracker guests", "Build and test the separate CPU inference worker"):
            self.assertLess(reconnect[0], names.index(cleanup))

    def test_only_trusted_native_pushes(self):
        self.assertEqual(trial.metadata(PUSH)["target"], "x86_64-unknown-linux-gnu")
        arm = dict(PUSH, RUNNER_ARCH="ARM64", GITHUB_REF="refs/heads/main",
                   RUSTUP_TOOLCHAIN="stable-aarch64-unknown-linux-gnu")
        self.assertEqual(trial.metadata(arm)["target"], "aarch64-unknown-linux-gnu")
        for key, value in dict(GITHUB_ACTIONS="false", RUNNER_ENVIRONMENT="self-hosted",
                               GITHUB_REPOSITORY="fork/kithrail", GITHUB_EVENT_NAME="pull_request",
                               GITHUB_REF="refs/tags/main", GITHUB_RUN_ID="1\n", GITHUB_RUN_ATTEMPT="0",
                               GITHUB_SHA="a" * 39, GITHUB_WORKSPACE="/tmp", RUNNER_OS="macOS",
                               RUNNER_ARCH="ARM64", RUSTUP_TOOLCHAIN="stable").items():
            with self.subTest(key=key), self.assertRaises(trial.Failure):
                trial.metadata({**PUSH, key: value})
            with self.subTest(missing=key), self.assertRaises(trial.Failure):
                trial.metadata({k: v for k, v in PUSH.items() if k != key})

    def test_wrong_checkout_and_modified_tracked_files(self):
        def rev(commit):
            return SimpleNamespace(stdout=os.fsencode(trial.ROOT) + b"\n" + commit.encode() + b"\n")
        with patch.object(subprocess, "run", return_value=rev("f" * 40)), self.assertRaises(trial.Failure):
            trial.checkout(PUSH["GITHUB_SHA"])
        with patch.object(subprocess, "run", side_effect=[rev(PUSH["GITHUB_SHA"]),
                          subprocess.CalledProcessError(1, "git")]) as git, self.assertRaises(subprocess.CalledProcessError):
            trial.checkout(PUSH["GITHUB_SHA"])
        self.assertIn("diff", git.call_args.args[0])
        self.assertTrue(git.call_args.kwargs["check"])

    def test_native_binary_checks(self):
        with tempfile.TemporaryDirectory() as tmp:
            executable = Path(tmp).resolve() / "binary"
            executable.write_bytes(b"\x7fELF\x02\x01\x01" + bytes(11) + b"\xb7\x00")
            executable.chmod(0o700)
            self.assertEqual(len(trial.fingerprint(executable, 183)), 64)
            with self.assertRaises(trial.Failure):
                trial.fingerprint(executable, 62)
            alias = executable.with_name("alias")
            alias.symlink_to(executable)
            with self.assertRaises(trial.Failure):
                trial.fingerprint(alias, 183)

    def test_offline_idle_and_identified_are_mandatory(self):
        self.assertEqual(trial.idle_device(json.dumps(IDLE)), DEVICE)
        for key, value in dict(network=0, peers={"other": {}}, accounts={"account": {}}, bindings=[{}],
                               projects=[{}], jobs=[{}], rewards={"state": "disabled"},
                               contribution={"enabled": True}, device=dict(DEVICE, endpoint="")).items():
            with self.subTest(key=key), self.assertRaises(trial.Failure):
                trial.idle_device(json.dumps({**IDLE, key: value}))
            with self.subTest(missing=key), self.assertRaises(trial.Failure):
                trial.idle_device(json.dumps({k: v for k, v in IDLE.items() if k != key}))
        with self.assertRaises(trial.Failure):
            trial.idle_device('{"network":true,' + json.dumps(IDLE)[1:])

    def connections(self, *, marker=trial.CONNECTED, last=IDLE, replaced=False, leftover=False, lost=False):
        server = Mock()
        server.poll.return_value = None
        server.wait.return_value = 0
        stages = []
        info = SimpleNamespace(st_dev=3, st_ino=5, st_mode=stat.S_IFSOCK | 0o600, st_uid=os.getuid())

        def run(args, env, stage, timeout=15):
            stages.append(stage)
            if stage == "status":
                self.assertEqual(args, ["node", "status"])
                return json.dumps(last if stages.count(stage) == 3 else IDLE).encode()
            if stage == "shutdown":
                self.assertEqual(args, ["node", "shutdown"])
                return b""
            self.assertEqual(args[0], "/usr/bin/xvfb-run")
            self.assertEqual(args[-4:], ["/usr/bin/dbus-run-session", "--", "app", "--verify-desktop"])
            if stage == "reconnection":
                if replaced:
                    info.st_ino += 1
                if lost:
                    server.poll.return_value = 0
                return marker
            return trial.CONNECTED

        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {"PRIVATE_RUNNER_DATA": "fixture"}):
            with (patch.object(trial, "child", return_value=nullcontext(server)) as child,
                  patch.object(trial, "run", side_effect=run),
                  patch.object(Path, "is_socket", return_value=True),
                  patch.object(Path, "lstat", return_value=info),
                  patch.object(os.path, "lexists", return_value=leftover)):
                trial.reconnect(Path(tmp), "node", "app")
            args, env = child.call_args.args
            self.assertEqual(args, ["node", "serve", "--offline"])
            self.assertEqual(env["KITHRAIL_HOME"], str(Path(tmp) / "node"))
            self.assertEqual(env["KITHRAIL_KEY_FILE"], str(Path(tmp) / "key"))
            self.assertEqual(stat.S_IMODE(Path(env["XDG_RUNTIME_DIR"]).stat().st_mode), 0o700)
            self.assertFalse({"PRIVATE_RUNNER_DATA", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"} & env.keys())
            self.assertFalse(any("SANDBOX" in key for key in env))
        self.assertEqual(stages, ["status", "first connection", "status", "reconnection", "status", "shutdown"])

    def test_two_desktop_sessions_one_private_profile(self):
        self.connections()

    def test_missing_or_duplicate_confirmation_and_discontinuity_fail(self):
        for case in [dict(marker=b""), dict(marker=b"\n".join([trial.CONNECTED] * 2)), dict(replaced=True),
                     dict(last=dict(IDLE, device=dict(DEVICE, id="4" * 64))), dict(last=dict(IDLE, jobs=[{}])),
                     dict(lost=True), dict(leftover=True)]:
            with self.subTest(case=case), self.assertRaises(trial.Failure):
                self.connections(**case)

    def test_timeout_targets_only_our_session(self):
        process = Mock(pid=1234)
        process.poll.return_value = None
        process.wait.side_effect = [subprocess.TimeoutExpired("test", 1), 0]
        with tempfile.TemporaryDirectory() as tmp, patch.object(subprocess, "Popen", return_value=process) as start:
            with patch.object(os, "killpg") as kill, self.assertRaisesRegex(trial.Failure, "^status$"):
                trial.run(["test"], trial.environment(Path(tmp)), "status", timeout=1)
        self.assertTrue(start.call_args.kwargs["start_new_session"])
        kill.assert_called_once_with(1234, signal.SIGTERM)

    def test_receipt_and_profile_cleanup_even_on_failure(self):
        identity = trial.metadata(PUSH)
        temporary = tempfile.TemporaryDirectory
        with temporary() as tmp:
            root = Path(tmp) / "checkout"
            def profile(prefix, dir):
                self.assertEqual(dir, "/tmp")
                return temporary(prefix=prefix, dir=tmp)

            with (patch.object(trial, "ROOT", root), patch.object(trial.sys, "platform", "linux"),
                  patch.object(os, "uname", return_value=SimpleNamespace(machine="x86_64")),
                  patch.object(os, "geteuid", return_value=1000), patch.object(trial, "checkout"),
                  patch.object(tempfile, "TemporaryDirectory", side_effect=profile),
                  patch.object(trial, "fingerprint", return_value="b" * 64),
                  patch.object(trial, "reconnect", side_effect=[None, trial.Failure("reconnection")]) as connect):
                report = trial.check(identity, "X64")
                self.assertFalse(connect.call_args.args[0].exists())
                with self.assertRaises(trial.Failure):
                    trial.check(identity, "X64")
                self.assertFalse(connect.call_args.args[0].exists())
        self.assertEqual(report, dict(identity, schema="kithrail.hosted-desktop.v1", status="passed",
                         binary_sha256={"kithraild": "b" * 64, "kithrail-desktop": "b" * 64},
                         dashboard_connections=2, offline_idle_snapshots=3, same_daemon=True,
                         same_device=True, socket_removed=True, package_verified=False, guest_verified=False))
        self.assertLessEqual(len(json.dumps(report)), 1024)

    def test_summary_is_bounded_and_diagnostics_are_private(self):
        for failure, result, value in [(None, 0, "passed"), (ValueError("private"), 1, "unused"),
                                       (trial.Failure("status"), 1, "unused"), (None, 1, "x" * 1024)]:
            out, err = io.StringIO(), io.StringIO()
            with (patch.dict(os.environ, PUSH, clear=True), patch.object(trial.sys, "argv", ["trial"]),
                  patch.object(os, "umask"), patch.object(trial.resource, "setrlimit"),
                  patch.object(trial, "check", side_effect=failure, return_value={"status": value}),
                  redirect_stdout(out), redirect_stderr(err)):
                self.assertEqual(trial.main(), result)
            self.assertEqual(out.getvalue(), "" if result else '{"status":"passed"}\n')
            self.assertNotIn("private", err.getvalue())


if __name__ == "__main__":
    unittest.main()
