"""Exercise the team wait loop with disposable status samples and a virtual clock."""
import contextlib
import io
import unittest
from unittest.mock import Mock, patch

import verify_distributed_team as team


MARKER = "Publisher offline while the other two peers review"
PRIVATE = 'private-name/path\n' + MARKER + '\n{"nodes": 123}\n'


def status():
    return dict(
        network=True, loopback_only=True, accounts={}, time=100,
        view=dict(spec=dict(publish=False, allowed_providers=["local"]), tasks={},
                  agents={PRIVATE: {}}, candidates={PRIVATE: dict(authors=["author"], reviews={})}),
        jobs=[dict(label=PRIVATE, operation=dict(kind="review", candidate=PRIVATE),
                   progress=dict(phase="Generating", step=PRIVATE, response_bytes=99))],
        bindings=[dict(provider="local", agent=PRIVATE, registered=True, retry_at=112),
                  dict(provider="local", model=PRIVATE, registered=False)],
        review_queue={PRIVATE: dict(remaining=2, eligible=2, remote_online=1, local=[
            dict(agent=PRIVATE, reason="Temporary retry delay", retry_at=108, hold=None),
            dict(agent="second", reason=PRIVATE, hold=PRIVATE)])},
        states={PRIVATE: "review"}, gates={PRIVATE: "review"}, pending_evidence={PRIVATE: {}},
        blocked="CPU limit", automatic_guest_blocked=PRIVATE,
        health=dict(cpu_pct=88, gpu_pct=PRIVATE, free_mib=700, memory_retry_secs=9),
        model_usage=[dict(activity="Reviewing", interruptions=3, model=PRIVATE),
                     dict(activity="Reviewing", interruptions=4, agent=PRIVATE),
                     dict(activity="Connecting", interruptions=1),
                     dict(activity=PRIVATE, interruptions=84)],
        activity=[dict(message=PRIVATE)])


class Clock:
    seconds = 0

    def monotonic(self):
        return self.seconds

    def sleep(self, seconds):
        self.seconds += seconds


class Diagnostics(unittest.TestCase):
    def setUp(self):
        self.clock = Clock()
        self.log = io.StringIO()
        self.node = Mock()
        self.snapshot = self.node.rpc.return_value = status()
        self.enterContext(patch.object(team, "time", self.clock))
        self.enterContext(contextlib.redirect_stdout(self.log))

    def wait(self, deadline, predicate, stage="peer review"):
        return team.wait_for([self.node], PRIVATE, deadline, predicate, stage)

    def test_immediate_timeout_needs_no_snapshot(self):
        with self.assertRaisesRegex(RuntimeError, r"Timed out during peer review elapsed_s=0 polls=0 changes=0$"):
            self.wait(0, self.fail)
        self.node.rpc.assert_not_called()
        self.assertEqual("", self.log.getvalue())

    def test_waiting_emits_heartbeat_and_latest_readings_without_double_counting(self):
        def idle(samples):
            sample = samples[0]
            sample["health"]["free_mib"] += 1
            sample["jobs"][0]["progress"]["response_bytes"] += 2

        with self.assertRaises(RuntimeError) as error:
            self.wait(61, idle)
        lines = self.log.getvalue().splitlines()
        self.assertEqual(len(lines), 3)
        for elapsed, line in zip([0, 30, 60], lines):
            self.assertIn(f"Team progress peer review elapsed_s={elapsed} ", line)
            self.assertIn("changes=0", line)
            self.assertIn("review_interruptions=7 connect_interruptions=1", line)
        message = str(error.exception)
        self.assertIn(f"polls={self.node.rpc.call_count} changes=0", message)
        self.assertIn(f"free_mib={699 + self.node.rpc.call_count}", message)
        for observed in ("registered=1/2", "jobs=review(1)", "phases=generating(1)", "votes=0 remaining=2",
                         "blocked=cpu(1),other(1)", "reviewers=other(1),retry(1)", "retries=2",
                         "next_retry_s=8", "cpu_pct=88", "memory_retry_secs=9", "review_interruptions=7"):
            self.assertIn(observed, message)
        self.assertNotIn("private-name", self.log.getvalue() + message)
        self.assertNotIn("gpu_pct=", message)

    def test_changes_are_aggregated_and_preserve_predicate_result(self):
        other = Mock()
        other.rpc.return_value = status()
        other.rpc.return_value["model_usage"] = []
        result = object()

        def advance(samples):
            if self.node.rpc.call_count == 1:
                samples[0]["bindings"].reverse()
                samples[0]["model_usage"].reverse()
            elif self.node.rpc.call_count == 2:
                samples[0]["model_usage"].append(dict(activity="Reviewing", interruptions=1))
            elif self.node.rpc.call_count == 3:
                samples[0]["view"]["candidates"][PRIVATE]["reviews"]["third"] = {}
                samples[0]["review_queue"][PRIVATE]["remaining"] = 1
            else:
                return result

        actual = team.wait_for([self.node, other], PRIVATE, 900, advance, "peer review")
        self.assertIs(actual, result)
        lines = self.log.getvalue().splitlines()
        self.assertEqual(len(lines), 3)
        self.assertIn("polls=3 changes=1", lines[1])
        self.assertIn("review_interruptions=8", lines[1].split("p1[")[0])
        self.assertIn("review_interruptions=0", lines[1].split("p1[")[1])
        self.assertIn("polls=4 changes=2", lines[2])
        self.assertIn("votes=1 remaining=1", lines[2])

    def test_repeated_interruptions_do_not_extend_the_shared_deadline(self):
        self.clock.seconds = 871  # Earlier stages spent most of the 900 seconds.

        def cancelled(samples):
            samples[0]["model_usage"][0]["interruptions"] += 1

        with self.assertRaisesRegex(RuntimeError, "Timed out during peer review"):
            self.wait(900, cancelled)
        self.assertGreaterEqual(self.clock.seconds, 900)
        self.assertLess(self.clock.seconds, 900.61)
        self.assertIn("changes=48", self.log.getvalue())

    def test_capacity_queue_and_health_do_not_expose_private_explanations(self):
        s = self.snapshot
        s["jobs"][0]["progress"] = None
        s["health"].update(memory_pressure=True, thermal_pending=True, hot=PRIVATE)
        local = s["review_queue"][PRIVATE]["local"]
        local[0]["reason"] = "Needs 16789 MiB of memory, 12345 MiB available after reserves"
        local[1]["reason"] = "Needs 16789 MiB of disk space, 12345 MiB available after reserves"
        local.append(dict(agent="last", reason=local[0]["reason"] + PRIVATE))
        self.assertTrue(self.wait(1, lambda _: True))
        line = self.log.getvalue()
        self.assertIn("reviewers=disk_reserved(1),memory_reserved(1),other(1)", line)
        self.assertIn("pressure=memory_pressure,thermal_pending", line)
        self.assertIn("eligible=2 remote_online=1", line)
        self.assertIn("phases=-", line)
        for value in ("private-name", "16789", "12345"):
            self.assertNotIn(value, line)

    def test_free_text_cannot_forge_a_final_record_or_marker(self):
        s = self.snapshot
        s["jobs"].append(dict(label=PRIVATE, operation=dict(kind=PRIVATE),
                              progress=dict(phase=PRIVATE, response_bytes=PRIVATE)))
        s["states"][PRIVATE] = s["gates"][PRIVATE] = PRIVATE
        s["model_usage"].append(dict(activity="Reviewing", interruptions=PRIVATE))
        s["health"].update(cpu_pct=PRIVATE, gpu_pct=101, memory_retry_secs=-1)
        with self.assertRaises(RuntimeError) as error:
            self.wait(1, lambda _: False, PRIVATE)
        for output in (self.log.getvalue(), str(error.exception)):
            self.assertEqual(len(output.splitlines()), 1)
            for value in ("private-name", MARKER, '{"nodes":', "gpu_pct=", "cpu_pct=", "memory_retry_secs="):
                self.assertNotIn(value, output)
            self.assertIn("states=other(1) gates=other(1)", output)
            self.assertIn("review_interruptions=7", output)

    def test_reviewer_and_scope_checks_still_precede_success(self):
        for invalid in ("author", "already reviewed", "remaining", "network"):
            with self.subTest(invalid=invalid):
                s = self.node.rpc.return_value = status()
                queue = s["review_queue"][PRIVATE]
                if invalid == "author":
                    queue["local"][0]["agent"] = "author"
                elif invalid == "already reviewed":
                    s["view"]["candidates"][PRIVATE]["reviews"][PRIVATE] = {}
                    queue["remaining"] = 1
                elif invalid == "remaining":
                    queue["remaining"] = 0
                else:
                    s["loopback_only"] = False
                with self.assertRaisesRegex(RuntimeError, "independence mismatch|loopback-only"):
                    self.wait(1, self.fail)


if __name__ == "__main__":
    unittest.main()
