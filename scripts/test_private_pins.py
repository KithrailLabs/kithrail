"""Public examples contain no project commits. Private inputs supply pins only."""
import json
import tempfile
import unittest
from pathlib import Path

from pilot_dependencies import PILOT, reviewed_pilot


class PrivatePins(unittest.TestCase):
    def test_public_templates_are_unbound(self):
        for name in ["kithrail","kithrail-regression","kithrail-scheduler","game-pilot","game-exports"]:
            spec=json.loads(PILOT.with_name(name+".json").read_bytes())
            self.assertTrue(all(r["revision"]=="0"*40 for r in spec["repos"]))
            self.assertEqual(spec["allowed_providers"],["local"])
            self.assertFalse(spec["publish"])
            if name.startswith("game"):
                self.assertEqual(spec["toolchains"]["studio"],"0"*40)

    def test_studio_binding_rechecks_authorization_and_ignores_injected_commands(self):
        spec=json.loads(PILOT.read_bytes())
        with tempfile.TemporaryDirectory(prefix="kr-pins-") as folder:
            path=Path(folder)/"review.json"
            def check():
                path.write_text(json.dumps({"spec":spec}))
                return reviewed_pilot(path)
            with self.assertRaises(ValueError):
                check()
            spec["repos"][0]["revision"]="d"*40
            spec["repos"][1]["revision"]="e"*40
            with self.assertRaises(ValueError):
                check()
            spec["toolchains"]["studio"]="d"*40
            self.assertEqual(check(), spec)
            spec["checks"][0]["argv"]=["arbitrary"]
            self.assertNotEqual(check()["checks"],spec["checks"])
            spec["allowed_providers"].append("cursor")
            with self.assertRaises(ValueError):
                check()
            spec["allowed_providers"]=["local"]
            spec["repos"][0]["inputs"].append("unrelated")
            with self.assertRaises(ValueError):
                check()
