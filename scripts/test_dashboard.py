"""A headless UI check never inherits a live model or download grant."""
import contextlib
import io
import os
from pathlib import Path
import unittest
from unittest.mock import patch

from verify_dashboard import options, environment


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

    def test_simulated_faults_never_enable_execution_or_remote_services(self):
        env = self.setup_env("--scenario", "safeguards")
        flags = {key.removeprefix("KITHRAIL_TEST_") for key in env if key.startswith("KITHRAIL_TEST_")}
        self.assertEqual(flags, {"CPU_BROWSER", "LIMITS", "HOST_LIMITS", "UPGRADE", "RELOCATION",
                                 "VALIDATION", "ACCESS", "SHARE"})
        for grant in ("--while-active", "--prepare-registry"):
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.setup_env("--scenario", "safeguards", grant)

    def test_setup_uses_only_an_offline_daemon_and_disposable_projects(self):
        for action in ("focus", "connect", "providers", "goals"):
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
