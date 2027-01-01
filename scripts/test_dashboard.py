"""A headless UI check never inherits a live model or download grant."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from verify_dashboard import OFFLINE_CASES, options, environment, main


class DashboardScope(unittest.TestCase):
    def setup_env(self, *extra):
        args = options(["--binary", "/fixture/kithraild", "--cache", "/fixture/cache", *extra])
        return environment(args, Path("/fixture/temporary"), args.cache)

    def test_default_excludes_real_accounts_downloads_and_activity_flags(self):
        with patch.dict(os.environ, {"KITHRAIL_TEST_LOCAL_TEAM":"1", "KITHRAIL_TEST_WHILE_ACTIVE":"1",
                                    "KITHRAIL_TEST_REGISTRY_MIB":"64", "KITHRAIL_HOME":"/private",
                                    "SSH_AUTH_SOCK":"private", "CODEX_HOME":"private"}):
            env = self.setup_env()
        self.assertEqual(env["HOME"], "/fixture/temporary")
        self.assertFalse(set(env) & {"SSH_AUTH_SOCK", "CODEX_HOME", "KITHRAIL_HOME"})
        self.assertEqual([k for k in env if k.startswith("KITHRAIL_TEST_")], ["KITHRAIL_TEST_CPU_BROWSER"])

    def test_progress_cases_are_isolated_and_never_start_live_models(self):
        with patch.dict(os.environ, {"KITHRAIL_TEST_LOCAL_TEAM":"1", "KITHRAIL_TEST_PUBLIC_PICKUP":"1"}):
            for case, flag in (("workforce", "WORKFORCE"), ("public-pickup", "PUBLIC_PICKUP"), ("fleet", "FLEET")):
                env = self.setup_env("--scenario", case)
                self.assertEqual({k for k in env if k.startswith("KITHRAIL_TEST_")},
                                 {"KITHRAIL_TEST_CPU_BROWSER", "KITHRAIL_TEST_" + flag})

    def test_offline_suite_cannot_inherit_or_request_extra_authority(self):
        conflicts = (("--scenario", "coding"), ("--scenario", "controls"), ("--scenario=controls",),
                     ("--fetch-tools",), ("--while-active",), ("--prepare-registry",),
                     ("--ollama-library", "/other"))
        for extra in conflicts:
            for args in (("--offline-suite", *extra), (*extra, "--offline-suite")):
                with self.subTest(args=args), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                    self.setup_env(*args)
        self.assertEqual(self.setup_env(), self.setup_env("--scenario", "controls"))
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            options(["--binary", "missing", "--offline-suite"])

    def test_one_build_and_one_fresh_private_home_for_each_offline_case(self):
        received = []
        output = io.StringIO()
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            cache = root/"tools"
            for entry in ("browsers", "npm"):
                (cache/entry).mkdir(parents=True)
            binary = root/"private-daemon"
            binary.write_bytes(b"fixture")
            binary.chmod(0o700)

            def check(command, *, cwd, env):
                self.assertEqual(command, ["node", "tests/dashboard.mjs"])
                self.assertTrue(cwd.is_dir())
                self.assertTrue(Path(env["HOME"]).is_dir())
                self.assertTrue(all(not Path(last["HOME"]).exists() for last in received))
                self.assertEqual(env["CFFIXED_USER_HOME"], env["HOME"])
                self.assertEqual(env["TMPDIR"], env["HOME"])
                self.assertEqual(env["KITHRAILD"], str(binary.resolve()))
                for forbidden in ("KITHRAIL_HOME", "KITHRAIL_TEST_LOCAL_TEAM", "KITHRAIL_TEST_GUEST",
                                  "KITHRAIL_TEST_REGISTRY_MIB", "KITHRAIL_TEST_OLLAMA", "SSH_AUTH_SOCK"):
                    self.assertNotIn(forbidden, env)
                received.append(env)

            with patch.dict(os.environ, {"KITHRAIL_TEST_LOCAL_TEAM":"1", "SSH_AUTH_SOCK":"private"}), \
                    patch("verify_dashboard.frontend") as build, \
                    patch("verify_dashboard.run", side_effect=check), contextlib.redirect_stdout(output):
                main(["--binary", str(binary), "--cache", str(cache), "--offline-suite"])
            build.assert_called_once()
            self.assertTrue(build.call_args.args[4])
            self.assertEqual(len(received), 10)
            self.assertEqual(len({entry["HOME"] for entry in received}), 10)
            self.assertTrue(all(not Path(entry["HOME"]).exists() for entry in received))
            for name, env in zip(OFFLINE_CASES, received, strict=True):
                self.assertEqual(env, environment(
                    options(["--binary", str(binary.resolve()), "--cache", str(cache.resolve()), "--scenario", name]),
                    Path(env["HOME"]), cache.resolve()) |
                    dict(UV_THREADPOOL_SIZE="1", RAYON_NUM_THREADS="1", GOMAXPROCS="1"))
            encoded = output.getvalue().strip().splitlines()[-1]
            self.assertNotIn(str(root), encoded)
            report = json.loads(encoded)
            self.assertEqual(set(report), {"suite", "status", "daemon_sha256", "elapsed_ms", "cases_ms"})
            self.assertEqual(report["suite"], "kithrail/dashboard-offline/v1")
            self.assertEqual(report["status"], "passed")
            self.assertEqual(report["daemon_sha256"], hashlib.sha256(b"fixture").hexdigest())
            self.assertEqual(tuple(report["cases_ms"]), OFFLINE_CASES)
            for value in (report["elapsed_ms"], *report["cases_ms"].values()):
                self.assertIs(type(value), int)
                self.assertGreater(value, 0)

    def test_failed_case_or_changed_binary_never_yields_a_passing_report(self):
        for changed in (False, True):
            with self.subTest(changed=changed), tempfile.TemporaryDirectory() as work:
                root = Path(work)
                for entry in ("browsers", "npm"):
                    (root/entry).mkdir()
                binary = root/"daemon"
                binary.write_bytes(b"fixture")
                binary.chmod(0o700)
                output = io.StringIO()
                homes = []

                def check(case, ui, scratch, cache):
                    homes.append(scratch)
                    if changed:
                        binary.write_bytes(b"replacement")
                    else:
                        raise RuntimeError("exited")

                with patch("verify_dashboard.frontend"), patch("verify_dashboard.exercise", side_effect=check), \
                        contextlib.redirect_stdout(output), self.assertRaises(RuntimeError):
                    main(["--binary", str(binary), "--cache", str(root), "--offline-suite"])
                self.assertNotIn("passed", output.getvalue())
                self.assertEqual(len(homes), len(OFFLINE_CASES) if changed else 1)
                self.assertTrue(all(not path.exists() for path in homes))

    def test_simulated_faults_never_enable_execution_or_remote_services(self):
        env = self.setup_env("--scenario", "safeguards")
        flags = {key.removeprefix("KITHRAIL_TEST_") for key in env if key.startswith("KITHRAIL_TEST_")}
        self.assertEqual(flags, {"CPU_BROWSER", "LIMITS", "HOST_LIMITS", "UPGRADE", "RELOCATION",
                                 "VALIDATION", "ACCESS", "SHARE"})
        for grant in ("--while-active", "--prepare-registry"):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.setup_env("--scenario", "safeguards", grant)

    def test_setup_uses_only_an_offline_daemon_and_disposable_projects(self):
        for action in ("focus", "connect", "providers", "goals", "farming"):
            with patch.dict(os.environ, {"CODEX_HOME":"/private", "KITHRAIL_TEST_LOCAL_TEAM":"1",
                                         "KITHRAIL_HOME":"/private", "SSH_AUTH_SOCK":"private"}):
                env = self.setup_env("--scenario", action)
            self.assertFalse(set(env) & {"CODEX_HOME", "KITHRAIL_HOME", "SSH_AUTH_SOCK"})
            for grant in ("--while-active", "--prepare-registry"):
                with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                    self.setup_env("--scenario", action, grant)
            self.assertEqual({k for k in env if k.startswith("KITHRAIL_TEST_")},
                             {"KITHRAIL_TEST_CPU_BROWSER", "KITHRAIL_TEST_" + action.upper()})

    def test_ollama_never_defaults_to_a_personal_library_or_an_unpinned_tag(self):
        args = ("--ollama-library", "/fixture/models", "--ollama-tag", "test:chat", "--approved-sha256", "a"*64)
        for extra in (args, ("--scenario", "ollama"), ("--scenario", "ollama", *args[:-1], "invalid")):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.setup_env(*extra)
        with patch.dict(os.environ, {"OLLAMA_MODELS": "/private", "KITHRAIL_TEST_SHA": "f"*64}):
            env = self.setup_env("--scenario", "ollama", *args)
        self.assertNotIn("OLLAMA_MODELS", env)
        self.assertEqual(env["KITHRAIL_TEST_SHA"], "a"*64)
        self.assertEqual(env["KITHRAIL_TEST_OLLAMA"], "/fixture/models")

    def test_generation_and_download_are_separate(self):
        for scenario, grant in [("scheduler","--while-active"), ("coding","--prepare-registry")]:
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.setup_env("--scenario", scenario, grant)
        self.assertNotIn("KITHRAIL_TEST_REGISTRY_MIB", self.setup_env("--scenario","scheduler"))
        self.assertNotIn("KITHRAIL_TEST_WHILE_ACTIVE", self.setup_env("--scenario","coding"))
        self.assertEqual(self.setup_env("--scenario","scheduler","--prepare-registry")["KITHRAIL_TEST_REGISTRY_MIB"], "64")
        self.assertEqual(self.setup_env("--scenario","coding","--while-active")["KITHRAIL_TEST_WHILE_ACTIVE"], "1")
