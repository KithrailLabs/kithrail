import json
from pathlib import Path
import re
import shlex
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import verify_claude_cli as checker


class OfflineClaudeTest(unittest.TestCase):
    def test_cli_flags_follow_the_rust_adapter(self):
        source = Path(__file__).resolve().parents[1]/"crates/claude-code/src/personal.rs"
        command = source.read_text().split("cmd.args([", 1)[1].split(".spawn()", 1)[0]
        self.assertEqual(tuple(re.findall(r'"(--[\w-]+)"', command)), checker.FLAGS)

    def test_header_checks_and_unsupported_versions(self):
        version = checker.LINUX_VERSION+" (Claude Code)"
        options = "\n".join("  "+flag+(" <arg>" if flag in checker.VALUES else "")+"   command"
                           for flag in checker.FLAGS)
        raw = f"boot\nKITHRAIL_CLI_VERSION\n{version}\nKITHRAIL_CLI_HELP\n{options}\nKITHRAIL_CLI_DONE\n"
        result = checker.assess_guest(raw)
        self.assertEqual(result["version"], checker.LINUX_VERSION)
        self.assertEqual(result["advertised_flags"], len(checker.FLAGS))
        partial = checker.assess_guest(raw.replace("--max-turns", "--hidden"))
        self.assertEqual(partial["documented_only"],["--max-turns"])
        self.assertFalse(partial["runtime_enforcement_checked"])
        self.assertFalse(result["account_checked"] or result["generation_attempted"])
        with self.assertRaises(checker.CheckError):
            checker.assess("2.1.247")
        for changed in (raw.replace("KITHRAIL_CLI_DONE", "early exit"),
                        raw.replace("--prompt-suggestions <arg>", "--prompt-suggestions"),
                        raw.replace("--tools", "--other   mentions --tools but does not support it"),
                        raw.replace(checker.LINUX_VERSION, "2.1.249")):
            with self.subTest(changed=changed), self.assertRaises(checker.CheckError):
                checker.assess_guest(changed)

    def test_only_the_isolated_guest_can_initialize_without_a_user_turn(self):
        args = checker.INIT_ARGS
        self.assertEqual(tuple(item for item in args if item.startswith("--")), checker.FLAGS)
        for flag, value in (("--max-turns", "1"), ("--tools",""), ("--permission-mode","dontAsk"),
                            ("--mcp-config",'{"mcpServers":{}}'), ("--setting-sources", ""),
                            ("--input-format","stream-json"), ("--output-format","stream-json")):
            self.assertEqual(args[args.index(flag)+1], value)
        frames = [shlex.split(row) for row in checker.init_script().decode().splitlines()
                  if row.startswith("printf ")]
        self.assertEqual(len(frames), 1)
        frame, = frames
        self.assertEqual(json.loads(frame[2]), {"type":"control_request", "request_id":"init",
                                                "request":{"subtype":"initialize"}})
        self.assertEqual(frame[3:], ["|", "/cli", *args, "||", "code=$?"])
        with (patch.object(checker.sys, "argv", ["check", "--desktop", "--initialize"]),
              patch.object(checker, "check") as host, patch.object(checker.sys,"stderr"),
              self.assertRaises(SystemExit)):
            checker.main()
        host.assert_not_called()

    def test_initialization_omits_identity_and_rejects_extra_actions(self):
        data = {"account":{}, "current_permission_mode":"dontAsk", "fast_mode_state":"off",
                "remote_control_auto_enable": False, "remote_control_auto_connect_default": False,
                "models":[{"value":"sonnet", "resolvedModel":"test-model"}]}
        def frames(**changes):
            return json.dumps({"type":"control_response","session_id":"no-report",
                               "response":{"subtype":"success", "request_id":"init",
                                           "response":dict(data, **changes)}})
        result = checker.init_result('{"type":"system"}\n'+frames())
        self.assertEqual(result["model_descriptors"],1)
        self.assertEqual(result["user_turns"],0)
        self.assertNotIn("test-model",json.dumps(result))
        self.assertNotIn("no-report",json.dumps(result))
        for bad in ["", "bad", "{}", "false", frames()+"\n"+frames(),
                    frames(remote_control_auto_enable=True), frames(current_permission_mode="default"),
                    frames(fast_mode_state="on"), frames(account={"email":"sensitive"}),
                    frames(models=[]), frames(models=[{"value":"alias"}]),
                    frames().replace('"request_id": "init"', '"request_id": "other"'),
                    frames().replace('"type":', '"type":"bad", "type":'),
                    '{"type":"control_request"}\n'+frames(), '{"type":"assistant"}\n'+frames()]:
            with self.subTest(bad=bad), self.assertRaises(checker.CheckError):
                checker.init_result(bad)

    def test_apple_signing_failure_blocks_even_version(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(checker.sys,"platform","darwin"):
            root = Path(folder)/"Contents"
            exe = root/"MacOS/claude"
            for target in [exe, root/"Info.plist",root/"_CodeSignature/CodeResources",root/"private"]:
                target.parent.mkdir(parents=True,exist_ok=True)
                target.write_bytes(b"fixture")
                target.chmod(0o700)
            with patch.object(checker.subprocess,"run") as command:
                command.return_value.returncode = 1
                with self.assertRaises(checker.CheckError):
                    checker.check(exe)
                self.assertEqual(command.call_count,1)
                self.assertEqual(command.call_args.args[0][0],"/usr/bin/codesign")
                self.assertIn("-R="+checker.REQUIREMENT,command.call_args.args[0])

            def inspect(args, **kwargs):
                if args[0] == "/usr/bin/codesign":
                    self.assertFalse((Path(args[-1]).parents[1]/"private").exists())
                    return subprocess.CompletedProcess([],0)
                self.assertEqual(args[0],"/usr/bin/sandbox-exec")
                self.assertEqual(args[-1],"--version")
                self.assertEqual(kwargs["stdin"],subprocess.DEVNULL)
                self.assertNotEqual(args[-2],exe)
                self.assertIn("(deny default)",checker.PROFILE)
                for permission in ("allow network","allow mach-lookup"):
                    self.assertNotIn(permission,checker.PROFILE)
                self.assertNotIn("ANTHROPIC_API_KEY",kwargs["env"])
                return subprocess.CompletedProcess([],0,b"2.1.345 (Claude Code)")

            with patch.object(checker.subprocess,"run",side_effect=inspect):
                result = checker.check(exe)
            self.assertIsNone(result["advertised_flags"])
            self.assertTrue(result["signature_verified"])

    def test_unsigned_metadata_and_wrong_bytes_do_not_boot(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(checker,"guest_output") as boot:
            root = Path(folder)
            data = {"name":checker.LINUX_NAME, "version":checker.LINUX_VERSION,
                    "dist":{"integrity":checker.LINUX_INTEGRITY, "signatures":[]}}
            (root/"worker.json").write_text(json.dumps(data))
            with self.assertRaises(checker.CheckError):
                checker.check_linux(root,root)
            data["dist"]["signatures"].append({"keyid":checker.REGISTRY_KEY_ID,"sig":"AAAA"})
            (root/"worker.json").write_text(json.dumps(data))
            (root/"worker.tgz").write_bytes(b"fixture")
            for code, error in [(1,"signature"), (0,"digest")]:
                with patch.object(checker.subprocess,"run") as signer:
                    signer.return_value.returncode = code
                    with self.assertRaisesRegex(checker.CheckError,error):
                        checker.check_linux(root,root)
            boot.assert_not_called()

    def test_guest_has_no_network_or_shared_disk(self):
        with patch.object(checker.subprocess,"run") as run:
            run.return_value = subprocess.CompletedProcess([],0,b"version")
            checker.guest_output(Path.cwd())
            args = run.call_args.args[0]
            self.assertEqual(args[args.index("-nic")+1],"none")
            self.assertIn("-nodefaults",args)
            self.assertEqual(run.call_args.kwargs["stdin"],subprocess.DEVNULL)
            for feature in ("-net", "-netdev", "-fsdev", "-virtfs", "-drive", "-blockdev"):
                self.assertNotIn(feature,args)
        self.assertEqual([line for line in checker.GUEST.splitlines() if b"/cli" in line],
                         [b"/cli --version", b"/cli --help"])
