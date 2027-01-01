"""Run without a provider profile, CLI, network or account."""
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import verify_codex_protocol as protocol


def fixture():
    def methods(names):
        return {"oneOf": [{"properties": {"method": {"enum": [name]}}} for name in names]}

    docs = {"ClientRequest": methods(protocol.REQUESTS), "ServerNotification": methods(protocol.EVENTS)}
    for key, fields in protocol.FIELDS.items():
        name, _, definition = key.partition(".")
        doc = docs.setdefault("v2/"+name, {"definitions": {}})
        if definition:
            doc = doc["definitions"].setdefault(definition, {})
        doc["properties"] = {field: {} for field in fields.split()}
    thread = docs["v2/ThreadStartParams"]["definitions"]
    turn = docs["v2/TurnStartParams"]["definitions"]
    thread["SandboxMode"] = {"enum": ["read-only"]}
    thread["AskForApproval"] = turn["AskForApproval"] = {"oneOf": [{"enum": ["never"]}]}
    turn["ReasoningSummary"] = {"enum": ["none"]}
    turn["SandboxPolicy"] = {"oneOf": [{"properties": {"type": {"enum": ["readOnly"]},
                                                        "networkAccess": {"type": "boolean"}}}]}
    return docs


class ProtocolTest(unittest.TestCase):
    def test_older_protocols_cannot_hide_missing_controls(self):
        docs = fixture()
        protocol.check_protocol(docs.__getitem__, protocol.FEATURES)
        for key, fields in protocol.FIELDS.items():
            name, _, definition = key.partition(".")
            doc = docs["v2/"+name]
            if definition:
                doc = doc["definitions"][definition]
            for field in fields.split():
                with self.subTest(name=key, field=field):
                    removed = doc["properties"].pop(field)
                    with self.assertRaises(ValueError):
                        protocol.check_protocol(docs.__getitem__, protocol.FEATURES)
                    doc["properties"][field] = removed
        with self.assertRaises(ValueError):
            protocol.check_protocol(docs.__getitem__, protocol.FEATURES-{"hooks"})
        turn = docs["v2/TurnStartParams"]["definitions"]
        turn["SandboxPolicy"]["oneOf"][0]["properties"]["networkAccess"]["type"] = "string"
        with self.assertRaises(ValueError):
            protocol.check_protocol(docs.__getitem__, protocol.FEATURES)

    def test_control_list_matches_runtime(self):
        source = (protocol.ROOT/"crates/providers/src/codex.rs").read_text()
        flags = re.search(r'for flag in \[(.*?)\]\s*\{\s*cmd\.args\(\["--disable"', source, re.S)
        self.assertIsNotNone(flags)
        disabled = set(re.findall(r'"([a-z_0-9]+)"', flags.group(1)))
        self.assertEqual(disabled | {"skip_host_skill_discovery"}, protocol.FEATURES)
        self.assertIn("features.skip_host_skill_discovery=true", source)

    def test_no_login_or_turn_and_no_personal_environment(self):
        with tempfile.TemporaryDirectory() as folder:
            exe = Path(folder).resolve()/"codex"
            exe.write_bytes(b"fixture executable")
            observed = []

            def run(argv, *, cwd, env, **options):
                observed.append(argv[1])
                self.assertEqual(argv[0], exe)
                self.assertTrue(Path(env["CODEX_HOME"]).is_relative_to(cwd))
                self.assertTrue(Path(env["CODEX_HOME"]).is_dir())
                for private in ("OPENAI_API_KEY", "CODEX_AUTH_JSON", "SSH_AUTH_SOCK", "GITHUB_TOKEN"):
                    self.assertNotIn(private, env)
                self.assertIs(options["stdin"], subprocess.DEVNULL)
                if argv[1:] == ["--version"]:
                    result = "codex-cli 1.0.1-alpha"
                elif argv[1:] == ["features", "list"]:
                    result = "\n".join(name+" stable false" for name in protocol.FEATURES)
                else:
                    self.assertEqual(argv[1:4], ["app-server", "generate-json-schema", "--out"])
                    for key, data in fixture().items():
                        file = Path(argv[4])/(key+".json")
                        file.parent.mkdir(parents=True, exist_ok=True)
                        file.write_text(json.dumps(data))
                    result = ""
                return subprocess.CompletedProcess(argv, 0, result.encode())

            with patch.object(subprocess, "run", side_effect=run):
                record = protocol.probe(exe)
            self.assertEqual(observed, ["--version", "features", "app-server"])
            self.assertFalse(record["account_tested"])
            self.assertEqual(record["turns_sent"], 0)
            self.assertNotIn(folder, json.dumps(record))


if __name__ == "__main__":
    unittest.main()
