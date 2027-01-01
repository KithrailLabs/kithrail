"""Check macOS personal service setup without launchctl, logins or a live daemon."""
import os
from pathlib import Path
import plistlib
import runpy
import subprocess
import sys
import tempfile
import unittest

import package

SCRIPT = package.ROOT / "packaging/macos/node_service.py"
service = runpy.run_path(str(SCRIPT))


@unittest.skipUnless(os.name == "posix", "Unix package files")
class PersonalService(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.home = Path(scratch.name).resolve() / "Example $user & test"
        self.profile = self.home / "Library/Application Support/Kithrail"
        self.db = self.profile / "organization.sqlite"
        self.profile.mkdir(mode=0o700, parents=True)
        self.db.write_bytes(bytes(4096))
        self.app = self.home / "Applications/Kithrail.app"
        self.binary = self.app / "Contents/MacOS/kithraild"
        self.binary.parent.mkdir(parents=True)
        self.binary.write_bytes(b"fixture only")
        self.binary.chmod(0o755)
        self.metadata = self.app / "Contents/Info.plist"
        self.metadata.write_bytes(plistlib.dumps({"CFBundleIdentifier": "com.kithraillabs.kithrail"}))
        self.file = self.home / (service["LABEL"] + ".plist")

    def render(self, mode="offline"):
        return service["render"](self.app, self.home, mode)

    def test_no_shell_account_or_installation_and_no_restart_on_success(self):
        self.assertIn("packaging/macos/node_service.py", package.reference_files())
        for mode, flag in [("offline", "--offline"), ("saved", "--resume-network")]:
            job = plistlib.loads(self.render(mode))
            self.assertEqual(job["Label"] + ".plist", self.file.name)
            self.assertEqual(job["ProgramArguments"], [str(self.binary), "--home", str(self.profile),
                                                       "serve", "--existing-profile", flag])
            self.assertEqual(job["EnvironmentVariables"],
                             {"HOME": str(self.home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"})
            self.assertIs(job["RunAtLoad"], True)
            self.assertEqual(job["KeepAlive"], {"SuccessfulExit": False})
            self.assertEqual(job["ThrottleInterval"], 60)
            self.assertEqual(job["LimitLoadToSessionType"], "Aqua")
            self.assertEqual(job["Umask"], 0o077)
            self.assertEqual(job["HardResourceLimits"], {"Core": 0})
        self.assertEqual(list(self.profile.iterdir()), [self.db])
        self.assertFalse((self.home / "Library/LaunchAgents").exists())
        with self.assertRaises(ValueError):
            self.render("direct")

    def test_profile_and_executable_must_already_exist_and_be_owned(self):
        self.profile.chmod(0o750)
        with self.assertRaises(ValueError):
            self.render()
        self.profile.chmod(0o700)
        self.db.unlink()
        with self.assertRaises(FileNotFoundError):
            self.render()
        self.db.write_bytes(b"")
        with self.assertRaises(ValueError):
            self.render()
        self.db.write_bytes(bytes(4096))
        self.binary.chmod(0o644)
        with self.assertRaises(ValueError):
            self.render()
        self.binary.chmod(0o755)
        self.metadata.write_bytes(plistlib.dumps({"CFBundleIdentifier": "org.example.other"}))
        with self.assertRaises(ValueError):
            self.render()

    def test_reject_redirected_files_and_unreviewed_edits(self):
        expected = self.render()
        self.file.write_bytes(expected)
        self.file.chmod(0o600)
        service["verify"](self.file, expected)
        with self.assertRaises(ValueError):
            service["verify"](self.file, self.render("saved"))
        self.file.chmod(0o644)
        with self.assertRaises(ValueError):
            service["verify"](self.file, expected)
        self.file.chmod(0o600)
        self.file.write_bytes(expected.replace(b"<false/>", b"<true/>"))
        with self.assertRaises(ValueError):
            service["verify"](self.file, expected)
        for path in (self.binary, self.db, self.metadata):
            with self.subTest(redirected=path.name):
                alternate = path.with_suffix(".other")
                path.rename(alternate)
                path.symlink_to(alternate)
                with self.assertRaises(ValueError):
                    self.render()
                path.unlink()
                alternate.rename(path)

    @unittest.skipUnless(sys.platform == "darwin" and os.geteuid() != 0, "macOS user tools")
    def test_mac_preview_lints_and_matches_offline_and_saved_modes(self):
        command = [sys.executable, "-IB", str(SCRIPT), "--bundle", str(self.app)]
        env = dict(HOME=str(self.home), PATH="/usr/bin:/bin", TMPDIR=str(self.home))
        for mode, flags in [("offline", []), ("saved", ["--transport", "saved"])]:
            raw = subprocess.check_output(command + flags, env=env, cwd=self.home)
            self.assertEqual(raw, self.render(mode))
            self.file.write_bytes(raw)
            self.file.chmod(0o600)
            subprocess.run(["/usr/bin/plutil", "-lint", str(self.file)], env=env,
                           check=True, capture_output=True)
            subprocess.run(command + flags + ["--check", str(self.file)], env=env,
                           check=True, capture_output=True)
        for variable in ["KITHRAIL_HOME", "KITHRAIL_KEY_FILE"]:
            result = subprocess.run(command, env={**env, variable: "other"}, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(result.stdout)
        self.assertFalse((self.home / "Library/LaunchAgents").exists())
