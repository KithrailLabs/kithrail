import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from verify_linux_core import build_env, cross, peer_tests


@unittest.skipUnless(os.name == "posix", "Unix-only cross-build")
class CrossTools(unittest.TestCase):
    def test_no_host_compiler_or_provider_inheritance(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            zig = root/"fake zig"
            zig.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
            zig.chmod(0o700)
            with patch.dict(os.environ, {"KITHRAIL_TEST_NAME": "old", "KITHRAIL_HOME": "owner",
                                         "PROVIDER_SECRET": "fixture"}):
                host = build_env(root, root/"target", 1)
            with patch("verify_linux_core.shutil.which", return_value=zig):
                linux, target = cross(host, root, "aarch64")
            self.assertEqual(target, "aarch64-unknown-linux-musl")
            self.assertTrue({"KITHRAIL_TEST_NAME", "KITHRAIL_HOME", "PROVIDER_SECRET"}.isdisjoint(linux))
            self.assertEqual(host["PATH"], os.environ["PATH"])
            tools = root/"cross"
            self.assertFalse((tools/"cc").exists())
            self.assertFalse((tools/"ar").exists())
            self.assertEqual(subprocess.check_output(["ranlib", "lib a.a"], env=linux, text=True),
                             "ranlib\nlib a.a\n")
            flags = ["--target=aarch64-unknown-linux-musl", "-O1", "test file.c", "x$y"]
            cc = linux["CC_aarch64_unknown_linux_musl"]
            plain = subprocess.check_output([cc, *flags], env=linux, text=True)
            self.assertEqual(plain.splitlines(),
                             ["cc", "-target", "aarch64-linux-musl", "-fno-sanitize=all", *flags[1:]])

    def test_target_name_is_not_a_command(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            env = build_env(root, root/"target", 1)
            with self.assertRaisesRegex(ValueError, "Unsupported"):
                cross(env, root, "unexpected injection")
            self.assertFalse((root/"cross").exists())

    def test_accounts_build_only_the_offline_guest(self):
        for exercise in ("sync", "accounts", "both"):
            with self.subTest(exercise=exercise), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                host, linux = {"home": "native"}, {"home": "linux"}
                args = SimpleNamespace(sysroot=None, cache=root, exercise=exercise, rounds=3, skew=-90)
                bins = {key: root/key for key in ("kithrail-guest", "kithrail-vm", "kithraild", "peer_bridge")}
                with patch("verify_linux_core.cross", return_value=(linux, "target")), \
                     patch("verify_linux_core.cargo", return_value=bins) as build, \
                     patch("verify_linux_core.subprocess.run") as run:
                    peer_tests(args, host, root)
                self.assertEqual(any(call.args[0] is host for call in build.call_args_list), exercise != "accounts")
                scripts = [call.args[0][2].name for call in run.call_args_list]
                self.assertIn("build_guest.py", scripts)
                self.assertEqual("verify_account_pool.py" in scripts, exercise != "sync")
                self.assertEqual("verify_peer_os.py" in scripts, exercise != "accounts")
