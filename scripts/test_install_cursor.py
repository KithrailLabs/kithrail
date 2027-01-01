"""Exercise file safety with a local fake adapter. No browser or credentials."""
import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

import install_cursor


@unittest.skipUnless(os.name == "posix", "The Cursor adapter runs on macOS and Linux")
class CursorInstall(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name) / "home"
        self.target = self.home / "adapters/cursor"
        self.work = Path(temp.name) / "work"
        (self.work / "node_modules").mkdir(parents=True)
        (self.work / "dist").mkdir()
        (self.work / "package.json").write_text(json.dumps({"name": "kithrail-cursor-adapter", "private": True}))
        (self.work / "package-lock.json").write_text("{}")
        (self.work / "dist/main.js").write_text("initial")
        self.assertIsNone(install_cursor.deploy(self.home, self.work, False))
        (self.work / "dist/main.js").write_text("replacement")

    def test_path_only_node_needs_a_supported_runtime_before_sign_in(self):
        tools = self.work / "shell"
        tools.mkdir()
        node = tools / "node"
        node.write_text("fixture only")
        node.chmod(0o700)
        with patch.dict(os.environ, {"PATH": str(tools)}), patch.object(install_cursor, "SYSTEM_NODES", ()):
            build = shutil.which("node")
            self.assertEqual(build, str(node))
            message = install_cursor.runtime_notice(self.home, build)
            self.assertIn("Cursor cannot start yet", message)
            self.assertIn("adapters/cursor-node/bin/node", message)
            self.assertIn("provider_files.node", message)
            private = self.home / "adapters/cursor-node/bin/node"
            private.parent.parent.mkdir(mode=0o700)
            private.parent.mkdir(mode=0o700)
            private.symlink_to(node)
            self.assertIn("cannot start", install_cursor.runtime_notice(self.home, build))
            private.unlink()
            shutil.copyfile(node, private)
            private.chmod(0o755)
            self.assertIn("cannot start", install_cursor.runtime_notice(self.home, build))
            private.chmod(0o500)
            self.assertIn("different Node", install_cursor.runtime_notice(self.home, build))
            self.assertIn("supported location", install_cursor.runtime_notice(self.home, private))

    def test_replace_explicitly_and_keep_previous_revision(self):
        with self.assertRaises(SystemExit):
            install_cursor.deploy(self.home, self.work, False)
        previous = install_cursor.deploy(self.home, self.work, True)
        self.assertEqual((previous / "dist/main.js").read_text(), "initial")
        self.assertEqual((self.target / "dist/main.js").read_text(), "replacement")
        self.assertFalse(previous.stat().st_mode & 0o077)

    def test_live_daemon_and_unknown_destination_refuse_replacement(self):
        import fcntl
        with (self.home / "daemon.lock").open("wb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            with self.assertRaisesRegex(SystemExit, "Stop this node"):
                install_cursor.deploy(self.home, self.work, True)
        (self.target / "package.json").write_text('{"name":"something-else"}')
        with self.assertRaisesRegex(SystemExit, "not a Kithrail adapter"):
            install_cursor.deploy(self.home, self.work, True)
        self.assertEqual((self.target / "dist/main.js").read_text(), "initial")
        previous = self.target.rename(self.target.with_name("moved"))
        self.target.symlink_to(previous)
        with self.assertRaises(SystemExit):
            install_cursor.deploy(self.home, self.work, True)
        self.assertTrue(self.target.is_symlink())

    def test_failed_activation_restores_the_previous_adapter(self):
        rename = Path.rename

        def fail(source, target):
            if source.parent.name.startswith(".install-"):
                raise OSError("activation failed")
            return rename(source, target)

        with patch.object(Path, "rename", fail), self.assertRaisesRegex(OSError, "activation failed"):
            install_cursor.deploy(self.home, self.work, True)
        self.assertEqual((self.target / "dist/main.js").read_text(), "initial")
        self.assertEqual(list(self.target.parent.iterdir()), [self.target])
