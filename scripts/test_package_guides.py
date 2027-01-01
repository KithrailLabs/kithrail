"""Check installed help without building the app or contacting GitHub."""
import ast
import json
import os
import plistlib
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest.mock import patch

import package


class InstalledGuides(unittest.TestCase):
    def test_mac_app_declares_only_the_private_workforce_service(self):
        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder)
            bundle = base / "Kithrail.app"
            (bundle / "Contents" / "MacOS").mkdir(parents=True)
            with patch.object(package, "run"), patch.object(package, "desktop_icon"):
                package.apple_bundle(package.argparse.Namespace(identity="-"), bundle, base)
            info = plistlib.loads((bundle / "Contents" / "Info.plist").read_bytes())
            self.assertEqual(info["CFBundleIconFile"], "Kithrail.icns")
            self.assertEqual(info["NSBonjourServices"], ["_kithfleet._tcp"])
            self.assertIn("approve", info["NSLocalNetworkUsageDescription"])

    def test_private_checkers_start_in_isolated_mode_outside_the_checkout(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / "soak.py").write_text("raise RuntimeError('untrusted working directory')\n")
            env = {k: os.environ[k] for k in ("PATH", "SYSTEMROOT") if k in os.environ}
            env.update(HOME=str(root), PYTHONPATH=str(root), TMPDIR=str(root))
            for script in ("verify_core_soak", "verify_local_team", "verify_parallel",
                           "verify_supervision", "verify_dashboard", "verify_distributed_team"):
                with self.subTest(script=script):
                    check = package.ROOT / "scripts" / (script + ".py")
                    result = subprocess.run([sys.executable, "-IB", check, "--help"], cwd=root,
                                            env=env, text=True, capture_output=True, timeout=30)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn("--help", result.stdout)
            self.assertEqual(list(root.iterdir()), [root / "soak.py"])

    def test_installed_checks_have_their_imports_without_a_source_checkout(self):
        scripts = {Path(f).stem: package.ROOT / f for f in package.reference_files()
                   if f.startswith("scripts/") and f.endswith(".py")}
        self.assertTrue({"verify_install", "verify_backlog", "verify_maintenance",
                         "verify_distributed_team", "trial_repository"} <= scripts.keys())
        available = scripts.keys() | sys.stdlib_module_names
        for path in scripts.values():
            tree = ast.parse(path.read_bytes(), filename=str(path))
            for node in ast.walk(tree):
                if isinstance(node, ast.ImportFrom):
                    self.assertEqual(node.level, 0, (path.name, node.lineno))
                    imports = [node.module]
                elif isinstance(node, ast.Import):
                    imports = [item.name for item in node.names]
                else:
                    continue
                for name in imports:
                    self.assertIn(name.partition(".")[0], available, (path.name, node.lineno, name))

    def test_peer_verification_examples_require_the_packaged_release(self):
        guide = (package.ROOT / "docs/peer-trial.md").read_text(encoding="utf-8")
        releases = re.findall(r"--require-release\s+([0-9][\w.+-]*)", guide)
        self.assertEqual(set(releases), {package.VERSION})

    def test_desktop_daemon_and_worker_report_the_same_preview(self):
        ui = package.ROOT / "desktop"
        for name in ["package.json", "package-lock.json", "src-tauri/tauri.conf.json"]:
            manifest = json.loads((ui / name).read_bytes())
            self.assertEqual(manifest["version"], package.VERSION, name)
            if name == "package-lock.json":
                self.assertEqual(manifest["packages"][""]["version"], package.VERSION)
        worker = package.ROOT / "workers/inference"
        manifest = tomllib.loads((worker / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertEqual(manifest["package"]["version"], package.VERSION)
        for root, programs in [(package.ROOT, {"kithraild", "kithrail-desktop", "kithrail-runtime"}),
                               (worker, {"kithrail-model"})]:
            lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
            local = {row["name"]: row["version"] for row in lock["package"]
                     if "source" not in row and row["name"].startswith("kithrail")}
            self.assertTrue(programs | {"kithrail-supervision"} <= local.keys())
            self.assertEqual(set(local.values()), {package.VERSION}, local)

    def test_readme_and_all_local_guides_can_be_followed_from_the_package(self):
        revision = "a" * 40
        with tempfile.TemporaryDirectory() as folder, patch.object(
                package, "source_revision", return_value=revision):
            data = Path(folder).resolve()
            package.copy_reference_files(data)
            for script in ("verify_core_soak.py", "soak.py", "verify_qualification.py",
                           "verify_maintenance.py"):
                self.assertEqual((data / "scripts" / script).read_bytes(),
                                 (package.ROOT / "scripts" / script).read_bytes())
            readme = (data / "README.md").read_text(encoding="utf-8")
            for artwork in ("core-on-dark.svg", "core-on-light.svg", "kithrail-network.svg"):
                asset = "docs/images/" + artwork
                self.assertIn(asset, readme)
                self.assertEqual((data / asset).read_bytes(), (package.ROOT / asset).read_bytes())
            self.assertIn("docs/native-builds.md", readme)
            self.assertIn("docs/getting-started.md#move-a-first-task", readme)
            for name in ["native-builds", "product-promises", "project-controls", "kithrail/CORE",
                         "contributions", "promise-verification"]:
                self.assertTrue((data / "docs" / f"{name}.md").is_file())
            checklist = (data / "docs/promise-verification.md").read_text(encoding="utf-8")
            self.assertIn("../examples/search)", checklist)
            self.assertTrue((data / "examples/search/check_search.py").is_file())
            base = "https://github.com/KithrailLabs/kithrail"
            self.assertIn(f"{base}/blob/{revision}/crates/runtime/src/tests/search.rs", checklist)
            guide = (data / "docs/getting-started.md").read_text(encoding="utf-8")
            self.assertIn(f"{base}/tree/{revision}/crates/kithraild", guide)
            self.assertFalse((data / "crates").exists())
            for path in data.rglob("*.md"):
                text = path.read_text(encoding="utf-8")
                for target in re.findall(r'(?:\]\(|(?:src|href)=")([^)"\s]+)', text):
                    if ":" in target:
                        self.assertTrue(target.startswith("https://"), (path, target))
                        continue
                    name, _, fragment = target.partition("#")
                    local = (path.parent / name).resolve() if name else path
                    self.assertTrue(local.is_relative_to(data) and local.exists(), (path, target))
                    if fragment and local.suffix == ".md":
                        headings = re.findall(r"^#+ (.+)$", local.read_text(encoding="utf-8"), re.M)
                        anchors = {re.sub(r"[^\w\- ]", "", h.lower()).replace(" ", "-") for h in headings}
                        self.assertIn(fragment, anchors, (path, target))
            for name in (package.ROOT / "packaging/licenses").glob("*.txt"):
                self.assertEqual((data / "packaging/licenses" / name.name).read_bytes(), name.read_bytes())

    def test_missing_private_or_escaping_resources_fail_the_build(self):
        with tempfile.TemporaryDirectory() as folder:
            data = Path(folder).resolve()
            for target in ["docs/secret.md", "../private.txt", "/path/on/host", "crates/no-such-file.rs",
                           "file:///private.txt", "//somehost/read", "C:/private.txt",
                           "%2e%2e/private.txt", "https://user@example.org/"]:
                with self.subTest(target=target):
                    (data / "README.md").write_text(f"[open]({target})", encoding="utf-8")
                    with self.assertRaises(ValueError):
                        package.rewrite_guide_links(data, "README.md", "main")

    def test_release_source_directory_does_not_pick_up_a_parent_repository(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(package, "ROOT", Path(folder)):
            with patch.object(package.subprocess, "run") as git:
                self.assertEqual(package.source_revision(), "main")
                git.assert_not_called()
