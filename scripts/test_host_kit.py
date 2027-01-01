"""Exercise the guest limits readout without performing a host installation."""
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import package


class Limits(unittest.TestCase):
    def test_native_cpu_targets_do_not_enable_unavailable_backends(self):
        for system, machine, backend, expected in (
                ("linux", "aarch64", "cpu", "aarch64"),
                ("linux", "x86_64", "cpu", "x86_64"),
                ("linux", "x86_64", "cuda", "x86_64"),
                ("darwin", "arm64", "metal", "aarch64"),
                ("darwin", "arm64", "cpu", "aarch64")):
            self.assertEqual(package.native_arch(system, machine, backend), expected)
        for system, machine, backend in (
                ("linux", "aarch64", "cuda"), ("linux", "aarch64", "metal"),
                ("linux", "x86_64", "metal"), ("linux", "armv7l", "cpu"),
                ("darwin", "arm64", "cuda"), ("darwin", "x86_64", "cpu"),
                ("win32", "x86_64", "cpu")):
            with self.assertRaises(ValueError):
                package.native_arch(system, machine, backend)

    def test_preflight_requires_matching_linux_host_4k_pages_and_administrator(self):
        kit = Path(__file__).resolve().parent.parent / "packaging/linux/install-host.py"
        preflight = runpy.run_path(str(kit))["preflight"]
        for arch in ("aarch64", "x86_64"):
            other = "aarch64" if arch == "x86_64" else "x86_64"
            for system, machine, page, expected in (
                    ("Darwin", arch, 4096, "architecture"), ("Linux", other, 4096, "architecture"),
                    ("Linux", arch, 16384, "4 KiB"), ("Linux", arch, 65536, "4 KiB"),
                    ("Linux", arch, 4096, "Root is required")):
                with self.subTest(arch=arch, machine=machine, page=page), \
                     patch("platform.system", return_value=system), patch("platform.machine", return_value=machine), \
                     patch("os.sysconf", return_value=page), patch("os.geteuid", return_value=1000):
                    with self.assertRaisesRegex(ValueError, expected):
                        preflight(None, [], arch)

    def test_arm64_preflight_still_requires_kvm_and_all_controllers(self):
        kit = Path(__file__).resolve().parent.parent / "packaging/linux/install-host.py"
        preflight = runpy.run_path(str(kit))["preflight"]
        with (patch("platform.system", return_value="Linux"),
              patch("platform.machine", return_value="aarch64"),
              patch("os.sysconf", return_value=4096), patch("os.geteuid", return_value=0),
              patch.object(Path, "is_char_device", return_value=False) as kvm,
              patch.object(Path, "read_text") as controllers):
            with self.assertRaisesRegex(ValueError, "KVM is required"):
                preflight(None, [], "aarch64")
            controllers.assert_not_called()
            kvm.return_value = True
            for available in ("cpu pids", "pids memory", "cpu memory"):
                controllers.return_value = available
                with self.assertRaisesRegex(ValueError, "cgroups v2"):
                    preflight(None, [], "aarch64")

    @unittest.skipUnless(shutil.which("bash"), "Bash host check")
    def test_hosted_boot_refuses_a_local_machine_forks_and_pull_requests(self):
        check = Path(__file__).resolve().parent / "check_hosted_kvm.sh"
        hosted = dict(GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
                      GITHUB_REPOSITORY="KithrailLabs/kithrail", GITHUB_EVENT_NAME="push",
                      GITHUB_REF="refs/heads/ci/native-builds", RUNNER_OS="Linux", RUNNER_ARCH="X64")
        for environment in [{}, *[dict(hosted, **change) for change in [
            dict(RUNNER_ENVIRONMENT="self-hosted"), dict(GITHUB_REPOSITORY="fork/kithrail"),
            dict(GITHUB_EVENT_NAME="pull_request"), dict(GITHUB_EVENT_NAME="workflow_dispatch"),
            dict(GITHUB_REF="refs/heads/unrelated"), dict(RUNNER_OS="macOS"), dict(RUNNER_ARCH="ARM64")
        ]]]:
            # No inherited environment, external utilities or privileged actions.
            result = subprocess.run([shutil.which("bash"), str(check)], capture_output=True,
                                    text=True, timeout=5, env=dict(environment, PATH="/nonexistent"))
            self.assertEqual(result.returncode, 2)
            self.assertIn("only for disposable hosted builds", result.stderr)

    def test_only_vm_limits_are_exposed_and_never_overwritten(self):
        kit = Path(__file__).resolve().parent.parent / "packaging/linux/install-host.py"
        write = runpy.run_path(str(kit))["write_guest_limits"]
        expected = dict(cores=4, memory_mib=2048, disk_mib=8192, pids=256, seconds=900)
        private = dict(uid_start=23420, slots=2, kernel_sha256="ignored",
                       limits=dict(expected, transfer_mib=4096, min_free_mib=1024))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "host-limits.json"
            write(path, private)
            self.assertEqual(json.loads(path.read_text()), expected)
            self.assertEqual(path.stat().st_mode & 0o777, 0o444)
            with self.assertRaises(FileExistsError):
                write(path, dict(private, limits=dict(expected, disk_mib=65536)))
            self.assertEqual(json.loads(path.read_text()), expected)


if __name__ == "__main__":
    unittest.main()
