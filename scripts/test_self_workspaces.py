"""Check the two development suites and their embedded acceptance test."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
CHECK = runpy.run_path(str(ROOT / "crates/project/src/self_project/check.py"))


class PriorityContract(unittest.TestCase):
    success = b"test required_scheduler_priority_order ... ok\n"

    def run_suite(self, *, runtime=False, status=0, output=success, workspace_failure=False):
        contract = (ROOT / "crates/project/src/self_project/priority_contract.rs").read_text()
        with tempfile.TemporaryDirectory() as directory:
            suite = Path(directory).resolve()
            tests = suite / "crates/scheduler/tests"
            tests.mkdir(parents=True)
            original = tests / "kithrail_priority_existing.rs"
            original.write_text("// A project can rename or replace its tests.")
            env = {"CARGO_NET_OFFLINE": "true"}
            commands = []

            def run(command, *, cwd, env, **options):
                commands.append(command)
                self.assertEqual(cwd, suite)
                self.assertEqual(env["CARGO_NET_OFFLINE"], "true")
                self.assertEqual(command[:2], ["cargo", "test"])
                self.assertIn("--offline", command)
                self.assertIn("--frozen", command)
                self.assertIn("--test-threads=1", command)
                if len(commands) == 1:
                    self.assertEqual(command[command.index("-p") + 1], "kithrail-scheduler")
                    target = tests / (command[command.index("--test") + 1] + ".rs")
                    self.assertNotEqual(target, original)
                    self.assertEqual(target.read_text(), contract)
                    options["stdout"].write(output)
                    return subprocess.CompletedProcess(command, status)
                self.assertEqual(list(tests.iterdir()), [original])
                self.assertIn("--workspace", command)
                self.assertIn("--tests", command)
                self.assertEqual("--no-fail-fast" in command, runtime)
                self.assertTrue(options["check"])
                if workspace_failure:
                    raise subprocess.CalledProcessError(101, command)
                return subprocess.CompletedProcess(command, 0)

            self.stdout, self.stderr = StringIO(), StringIO()
            with patch.object(subprocess, "run", run), redirect_stdout(self.stdout), redirect_stderr(self.stderr):
                try:
                    CHECK["verify_workspace"](suite, env, contract, runtime)
                finally:
                    self.assertEqual(len(commands), 2)
                    self.assertEqual(list(tests.iterdir()), [original])
                    self.assertTrue(original.read_text().startswith("// A project"))

    def test_installed_test_precedes_both_ordinary_suites(self):
        for runtime in [False, True]:
            with self.subTest(runtime=runtime):
                self.run_suite(runtime=runtime)
                self.assertIn("Verified scheduler priority contract", self.stdout.getvalue())

    def test_green_workspace_cannot_hide_a_missing_or_failed_contract(self):
        for status, output in [(0, b""), (0, b"running 0 tests\n"), (101, self.success),
                               (0, b"test unrelated ... ok\n"), (101, self.success.replace(b"ok", b"FAILED"))]:
            with self.subTest(status=status, output=output):
                with self.assertRaisesRegex(ValueError, "Required scheduler priority test"):
                    self.run_suite(status=status, output=output)
                self.assertNotIn("Verified", self.stdout.getvalue())

    def test_seeded_defect_preserves_the_ordinary_failure(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.run_suite(status=101, output=self.success.replace(b"ok", b"FAILED"),
                           workspace_failure=True)
        self.assertIn("Scheduler priority contract rejected the order", self.stdout.getvalue())


class SelfWorkspaces(unittest.TestCase):
    def test_offline_manifest_resolution_without_the_rest_of_the_checkout(self):
        for runtime, expected in [(False, 6), (True, 17)]:
            with self.subTest(runtime=runtime), tempfile.TemporaryDirectory() as directory:
                packages = CHECK["workspace_packages"](runtime)
                self.assertEqual(len(set(packages)), expected)
                self.assertEqual("fleet" in packages, runtime)
                targets = ["crates/" + name for name in packages]
                suite = Path(directory).resolve()
                # No project code, user Cargo configuration or build scripts
                # need to run for Cargo to resolve platform-specific paths.
                for target in targets:
                    (suite / target / "src").mkdir(parents=True)
                    (suite / target / "src/lib.rs").touch()
                    shutil.copyfile(ROOT / target / "Cargo.toml", suite / target / "Cargo.toml")
                shutil.copyfile(ROOT / "Cargo.lock", suite / "Cargo.lock")
                (suite / "Cargo.toml").write_text(
                    CHECK["reduced_manifest"](ROOT, targets), encoding="utf-8")
                listing = subprocess.check_output(
                    ["cargo", "metadata", "--offline", "--frozen", "--no-deps", "--format-version", "1"],
                    cwd=suite, timeout=30)
                actual = {Path(pkg["manifest_path"]).parent.relative_to(suite).as_posix()
                          for pkg in json.loads(listing)["packages"]}
                self.assertEqual(actual, set(targets))
