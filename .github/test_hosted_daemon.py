"""Exercise both hosted daemon gates without using KVM or invoking sudo."""
from pathlib import Path
import shutil
import subprocess
import unittest


SCRIPT = Path(__file__).with_name("hosted-daemon.sh")
PUSH = dict(GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
            RUNNER_OS="Linux", RUNNER_ARCH="X64", GITHUB_EVENT_NAME="push",
            GITHUB_REF="refs/heads/ci/native-builds", GITHUB_REPOSITORY="KithrailLabs/kithrail")


class HostedDaemon(unittest.TestCase):
    def denied(self, env, *args):
        # No inherited environment, tools on PATH or runner directory.
        result = subprocess.run([shutil.which("bash"), SCRIPT, *args], timeout=5, text=True,
                                env=dict(env, PATH="/nonexistent"), capture_output=True)
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        self.assertEqual(result.stderr, "Only for disposable hosted Linux builds on trusted pushes.\n")

    def test_no_local_or_external_jobs(self):
        for mode in ("save", "verify"):
            self.denied({}, mode)
            for key, value in [("RUNNER_ENVIRONMENT", "self-hosted"), ("RUNNER_OS", "macOS"),
                               ("GITHUB_EVENT_NAME", "workflow_dispatch"), ("RUNNER_ARCH", "ARM64"),
                               ("GITHUB_REF", "refs/heads/other"), ("GITHUB_REF", "refs/tags/main"),
                               ("GITHUB_REPOSITORY", "fork/kithrail"), ("GITHUB_ACTIONS", "false"),
                               ("GITHUB_EVENT_NAME", "pull_request"), ("GITHUB_EVENT_NAME", "pull_request_target")]:
                with self.subTest(mode=mode, key=key, value=value):
                    self.denied({**PUSH, key: value}, mode)

    def test_operation_is_mandatory_and_exact(self):
        for args in [(), ("run",), ("save", "verify"), ("verify", "extra")]:
            self.denied(PUSH, *args)


if __name__ == "__main__":
    unittest.main()
