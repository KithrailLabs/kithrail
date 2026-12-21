"""Resolve the exact local package lists used in the two development guests."""
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
CHECK = runpy.run_path(str(ROOT / "crates/project/src/self_project/check.py"))


class SelfWorkspaces(unittest.TestCase):
    def test_offline_manifest_resolution_without_the_rest_of_the_checkout(self):
        for runtime, expected in [(False, 6), (True, 16)]:
            with self.subTest(runtime=runtime), tempfile.TemporaryDirectory() as directory:
                packages = CHECK["workspace_packages"](runtime)
                self.assertEqual(len(set(packages)), expected)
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
