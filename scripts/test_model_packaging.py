"""Shipping the runtime must never imply consent to download model weights."""
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import package


class ModelPackaging(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.bin = self.dir / "bin"
        self.data = self.dir / "data"
        self.data.mkdir()
        self.args = SimpleNamespace(team_weights=None, weights=None, no_weights=False)

    def test_default_native_and_worker_kit_have_no_weights(self):
        for include, no_weights in [(None, False), (False, False), (False, True)]:
            with self.subTest(include=include, no_weights=no_weights):
                if include is not None:
                    self.args.include_orchestrator = include
                self.args.no_weights = no_weights
                with patch.object(package.subprocess, "check_output", return_value=b"[]") as calls:
                    package.add_model(self.args, self.bin, self.data, self.dir)
                calls.assert_called_once_with([self.bin / "kithraild", "catalog"])
                self.assertFalse((self.data / "models").exists())
                self.assertEqual((self.data / "catalog.json").read_bytes(),
                                 (package.ROOT / "crates/inference/catalog.json").read_bytes())

    def test_only_explicit_orchestrator_provisions_a_download(self):
        weights = self.dir / "fixture.gguf"
        weights.write_bytes(b"packaging test")
        row = dict(name=package.LOCAL_TEAM[0], file=weights.name,
                   bytes=weights.stat().st_size, sha256=package.sha(weights))
        self.args.include_orchestrator = True
        with patch.object(package.subprocess, "check_output", side_effect=[
                json.dumps([row]), json.dumps({"weights": str(weights)})]) as calls:
            package.add_model(self.args, self.bin, self.data, self.dir)
        self.assertEqual(calls.call_count, 2)
        self.assertEqual(calls.call_args.args[0][-3:], ["provision", "--quota-mib", "611"])
        self.assertEqual(package.sha(self.data / "models" / weights.name), row["sha256"])

    def test_offline_copy_must_match_the_signed_digest(self):
        weights = self.dir / "fixture.gguf"
        weights.write_bytes(b"packaging test")
        self.args.weights = weights
        row = dict(name=package.LOCAL_TEAM[0], file=weights.name,
                   bytes=weights.stat().st_size, sha256="0" * 64)
        with patch.object(package.subprocess, "check_output", return_value=json.dumps([row])) as calls:
            with self.assertRaisesRegex(ValueError, "signed catalog"):
                package.add_model(self.args, self.bin, self.data, self.dir)
        calls.assert_called_once_with([self.bin / "kithraild", "catalog"])


if __name__ == "__main__":
    unittest.main()
