"""Synthetic evidence only. Never execute the guest launcher."""
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

import hosted_kvm_receipt as kvm


ENV = dict(GITHUB_REPOSITORY="KithrailLabs/kithrail", GITHUB_REF="refs/heads/ci/native-builds",
           GITHUB_SHA="a" * 40, GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="2",
           KVM_PRESENT="true", KVM_OUTCOME="success")
MAIN = kvm.COMMON + kvm.FINAL
FULL = kvm.COMMON + kvm.FULL + kvm.FINAL


def records(groups):
    return "".join(f"{i} {name}\n" for i, name in enumerate(groups)).encode()


class HostedReceipt(unittest.TestCase):
    def test_shell_selections_match_both_profiles(self):
        script = Path(__file__).with_name("check_hosted_kvm.sh").read_text()
        calls = re.findall(r'^([ ]*)check_guest "\$(?:runtime|tests)" (.+)$', script, re.M)
        self.assertEqual(tuple(name for _, name in calls), FULL)
        self.assertEqual(tuple(name for indent, name in calls if not indent), MAIN)
        self.assertIn("actual_development_tools", kvm.FULL)
        for branch, groups in (("main", MAIN), ("ci/native-builds", FULL)):
            env = dict(ENV, GITHUB_REF="refs/heads/" + branch)
            result = kvm.receipt(env, records(groups))
            self.assertEqual(result["status"], "passed")
            self.assertEqual(result["commit"], ENV["GITHUB_SHA"])
            self.assertEqual(result["expected_groups"], len(groups))
            self.assertEqual(result["completed_groups"], [
                dict(tests=group.split(), cleanup_ms=i) for i, group in enumerate(groups)])

    def test_no_partial_duplicate_swapped_or_injected_pass(self):
        for groups in ((), MAIN, FULL[:-1], FULL + FULL[:1], FULL[:2] + FULL[1:],
                       (FULL[1], FULL[0]) + FULL[2:]):
            self.assertEqual(kvm.receipt(ENV, records(groups))["status"], "failed")
        for raw in (records(FULL)[:-1], b"-1 test\n", b"0 private-note\n",
                    b"0 " + b"x" * kvm.MAX_BYTES, b"\xff"):
            result = kvm.receipt(ENV, raw)
            self.assertEqual(result["reason"], "invalid_evidence")
            self.assertNotIn("private-note", json.dumps(result))
        for change in (dict(GITHUB_SHA="aa"), dict(GITHUB_RUN_ID="0"),
                       dict(GITHUB_REF="refs/heads/other"), dict(GITHUB_REPOSITORY="fork/kithrail")):
            with self.assertRaises(ValueError):
                kvm.receipt(dict(ENV, **change), records(FULL))

    def test_exit_summary_and_bounded_file_agree(self):
        for device, outcome, groups, status in (
                ("true", "success", FULL, "passed"),
                ("false", "skipped", (), "skipped"),
                ("false", "skipped", FULL, "failed"),
                ("true", "skipped", (), "failed"),
                ("true", "failure", (), "failed"),
                ("true", "failure", FULL[:3], "failed"),
                ("true", "failure", FULL, "failed"),
                ("true", "success", FULL[:-1], "failed")):
            with self.subTest(device=device, outcome=outcome, groups=len(groups)), \
                    tempfile.TemporaryDirectory() as tmp:
                folder = Path(tmp) / "kithrail-kvm"
                folder.mkdir()
                (folder / "groups").write_bytes(records(groups))
                summary = Path(tmp) / "summary"
                env = dict(ENV, RUNNER_TEMP=tmp, GITHUB_STEP_SUMMARY=str(summary),
                           KVM_PRESENT=device, KVM_OUTCOME=outcome)
                run = subprocess.run([sys.executable, "-IB", kvm.__file__], env=env, timeout=5)
                self.assertEqual(run.returncode, int(status == "failed"))
                raw = (folder / "receipt.json").read_bytes()
                self.assertLessEqual(len(raw), kvm.MAX_BYTES)
                self.assertIn(sha256(raw).hexdigest(), summary.read_text())
                self.assertEqual(json.loads(raw)["status"], status)
