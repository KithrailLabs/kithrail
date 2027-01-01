"""Check the boundaries of the optional self-project adoption exercise."""
from contextlib import redirect_stderr
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import verify_install as install
import verify_local_team as trial


class BaselineCapacity(unittest.TestCase):
    def setUp(self):
        self.state = dict(
            contribution=dict(min_free_mib=1024, max_cpu_percent=85),
            resource_limits=dict(guest=dict(memory_mib=1024)),
            health=dict(total_mib=4096, free_mib=2048, hot=False, cpu_pct=61),
            automatic_guest_blocked="Waiting for inactivity", blocked="Waiting for inactivity",
        )

    def test_manual_check_keeps_guest_and_owner_memory_reservations(self):
        self.assertIsNone(install.baseline_hold(self.state))
        self.state["health"]["free_mib"] -= 1
        self.assertEqual(install.baseline_hold(self.state), "Waiting for memory pressure to clear")
        self.state["resource_limits"]["guest"]["memory_mib"] = 512
        self.assertIsNone(install.baseline_hold(self.state))
        for invalid in (0, None, True, 512.0):
            self.state["resource_limits"]["guest"]["memory_mib"] = invalid
            with self.assertRaisesRegex(RuntimeError, "guest memory"):
                install.baseline_hold(self.state)

    def test_guest_cooldown_unmasks_and_resets_the_full_quiet_interval(self):
        now = 0
        def advance(seconds):
            nonlocal now
            now += seconds

        def sample(op, *, project):
            self.assertEqual((op, project), ("status", "offline"))
            if now == 14:
                return dict(self.state, automatic_guest_blocked="Waiting for CPU load to settle")
            return self.state

        with patch.object(install.time, "monotonic", side_effect=lambda: now), \
                patch.object(install.time, "sleep", side_effect=advance), patch("builtins.print") as report:
            self.assertIs(install.wait_for_capacity(sample, "offline", timeout=32), self.state)
        self.assertEqual(now, 30)
        report.assert_called_once_with("Waiting for CPU load to settle", flush=True)

    def test_existing_local_and_diagnostic_holds_remain_in_force(self):
        self.assertEqual(install.baseline_hold(dict(self.state, blocked="GPU limit")), "GPU limit")
        state = dict(diagnostic_wait=dict(guest=None), installation=None)
        with patch.object(install.time, "sleep") as tick, \
                patch.object(install.time, "monotonic", side_effect=lambda: tick.call_count):
            self.assertIs(install.wait_for_capacity(Mock(return_value=state), diagnostic="guest"), state)
        self.assertEqual(tick.call_count, 15)


class SelfProject(unittest.TestCase):
    def test_adoption_is_explicit_and_only_for_the_disposable_clone(self):
        args = ["verify_local_team.py", "--daemon", "unused", "--vm", "unused",
                "--worker", "unused", "--image", "unused", "--weights", "unused"]
        with patch.object(trial, "test") as run:
            for option in ([], ["--self-test"], ["--pilot", "unused"]):
                with patch("sys.argv", args + option + ["--check-adoption"]), redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit):
                        trial.main()
            run.assert_not_called()
            for option in ([], ["--check-adoption"]):
                with patch("sys.argv", args + ["--self-project"] + option):
                    trial.main()
                    self.assertEqual(run.call_args.args[0].check_adoption, bool(option))

    def test_offline_trial_requires_pause_and_rejects_hosted_activity(self):
        providers = ["claude", "codex", "cursor", "local"]
        state = dict(view=dict(spec=dict(allowed_providers=providers, publish=False),
                               project_paused=True, agents={}), accounts={}, validation=False,
                     bindings=[], model_usage=[], jobs=[])
        trial.check_provider_trial(state)
        for change in [dict(accounts={"new": {}}), dict(validation=True),
                       dict(view=dict(state["view"], project_paused=False))]:
            with self.assertRaises(RuntimeError):
                trial.check_provider_trial(dict(state, **change))
        sample = dict(model="test", provider="local", calls=2, failures=0, interruptions=1)
        state.update(model_usage=[sample], validation=True, bindings=[dict(provider="local")])
        with patch("builtins.print"):
            trial.check_provider_trial(state, ["test"])
        for change in [dict(provider="cursor"), dict(calls=1), dict(model="other")]:
            with self.assertRaises(RuntimeError):
                trial.check_provider_trial(dict(state, model_usage=[dict(sample, **change)]), ["test"])

    def test_measured_work_is_a_separate_code_scenario(self):
        args = ["verify_local_team.py", "--daemon", "unused", "--vm", "unused",
                "--worker", "unused", "--image", "unused", "--weights", "unused", "--measured"]
        with patch.object(trial, "test") as run:
            for flag in ["--self-project", "--boarding", "--provider-trial", "--multi", "--large", "--broad"]:
                with patch("sys.argv", [*args, flag]), redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit):
                        trial.main()
            run.assert_not_called()
            with patch("sys.argv", args):
                trial.main()
            self.assertTrue(run.call_args.args[0].code)
            self.assertTrue(run.call_args.args[0].measured)

    def test_measured_work_checks_receipts_against_real_bytes(self):
        node = Mock()
        metric = dict(check="destination", comparison="at_most", value="32.0")
        evidence = [dict(proof=x) for x in ["test", "one", "two"]]
        votes = {f["proof"]: dict(reruns=[f], reviewer=f["proof"]) for f in evidence[1:]}
        candidate = dict(artifact="result", measurement=metric, checks=evidence[:1], reviews=votes)
        progress = dict(phase="Awaiting integration", candidate="change",
                        observations=[dict(f, available=True, reviewer=f["proof"] if n else None)
                                      for n, f in enumerate(evidence)])
        state = dict(view=dict(candidates=dict(change=candidate), goals=dict(request=dict(target=metric))),
                     goal_status=dict(request=progress))
        report = dict(status=0, artifact="result", stdout="2\n")
        node.rpc.return_value = dict(report=report, validation=dict(problem=None, historical=False, goal="limit"))
        result = dict(changes=[dict(path="route.sh", data="YQo=")])
        with patch("builtins.print"):
            trial.check_measurements(node, "repo", "request", state, "change", result)
        self.assertEqual(node.rpc.call_count, 3)
        progress["observations"][1]["reviewer"] = "two"
        with self.assertRaisesRegex(RuntimeError, "attributes"):
            trial.check_measurements(node, "repo", "request", state, "change", result)
        progress["observations"][1]["reviewer"] = "one"
        report["stdout"] = "1"
        with self.assertRaisesRegex(RuntimeError, "disagrees"):
            trial.check_measurements(node, "repo", "request", state, "change", result)
        votes["two"]["reruns"] = [evidence[0]]
        with self.assertRaisesRegex(RuntimeError, "inconsistent"):
            trial.check_measurements(node, "repo", "request", state, "change", result)

    def test_checkout_with_an_origin_is_never_modified(self):
        with tempfile.TemporaryDirectory(prefix="kr-guard-") as directory:
            root = Path(directory).resolve()
            repo = root/"fixture"
            repo.mkdir()
            trial.git(repo, "init", "-q", "-b", "main")
            trial.git(repo, "commit", "--allow-empty", "-qm", "Base")
            head = trial.git(repo, "rev-parse", "HEAD")
            trial.git(repo, "remote", "add", "origin", str(root/"unavailable"))
            node = Mock()
            with self.assertRaisesRegex(RuntimeError, "remote-free"):
                trial.check_self_adoption(root, node, "project", "candidate", "task", root/"unused",
                                          head, "crates/providers/tests/thread_budget.rs", [])
            node.rpc.assert_not_called()
            self.assertEqual(trial.git(repo, "rev-parse", "HEAD"), head)
            self.assertEqual(trial.git(repo, "status", "--porcelain"), "")

    def test_passing_baseline_for_an_older_revision_is_insufficient(self):
        node = Mock()
        node.rpc.side_effect = [None, dict(jobs=[], spec_hash="new",
            baseline=dict(spec="old", passed=True, failure=None))]
        with self.assertRaisesRegex(RuntimeError, "new baseline failed"):
            trial.revised_baseline(node, "project")

    @patch("builtins.print")
    @patch.object(trial, "wait_for_capacity", return_value={"spec_hash": "pin"})
    def test_only_memory_interrupted_boot_can_retry(self, wait, _print):
        node = Mock()
        report = dict(spec="pin", passed=False, checks=[], phase="preparing the private VM",
                      failure="Interrupted by local or project policy")
        hold = dict(spec_hash="pin", jobs=[], baseline=report, blocked="Memory pressure")
        done = dict(hold, baseline=dict(report, passed=True, failure=None, phase=None, checks=[{}]))
        node.rpc.side_effect = [None, hold, None, done]
        self.assertTrue(trial.revised_baseline(node, "example", boot_retries=2)["passed"])
        wait.assert_called_once_with(node.rpc, "example")
        wait.reset_mock()
        for state in [dict(hold, blocked="Contributions paused"),
                      dict(hold, baseline=dict(report, checks=[{"status": 1}])),
                      dict(hold, baseline=dict(report, phase="Running checks")),
                      dict(hold, baseline=dict(report, failure="Guest failed"))]:
            node.rpc.side_effect = [None, state]
            with self.assertRaisesRegex(RuntimeError, "new baseline failed"):
                trial.revised_baseline(node, "example", boot_retries=2)
        wait.assert_not_called()
        node.rpc.side_effect = [None, hold] * 3
        with self.assertRaisesRegex(RuntimeError, "new baseline failed"):
            trial.revised_baseline(node, "example", boot_retries=2)
        self.assertEqual(wait.call_count, 2)
        wait.return_value = {"spec_hash": "changed"}
        node.rpc.side_effect = [None, hold]
        with self.assertRaisesRegex(RuntimeError, "Project changed"):
            trial.revised_baseline(node, "example", boot_retries=2)


if __name__ == "__main__":
    unittest.main()
