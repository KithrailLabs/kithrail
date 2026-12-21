"""Exercise the guest limits readout without performing a host installation."""
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest


class Limits(unittest.TestCase):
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
