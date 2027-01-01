"""Check the independent report verifier with explicit invented measurements."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from verify_core_soak import (
    FORMAT, LEGACY_FORMAT, WEEK, ContinuityError, HostClock, canonical, schedule, sha, summarize, trace,
)

BINARY = sha("untrusted-binary")


def short_trace(*, legacy=False, week=False):
    seconds, interval, count = (WEEK, 60, 10_080) if week else (30, 2, 12)
    rows = [dict(kind="start", format=LEGACY_FORMAT if legacy else FORMAT,
                 binary=BINARY, initial_bytes=123, started_at=1000,
                 seconds=seconds, interval=interval, disrupt_every=3, max_mib=128,
                 peers=[sha(("node", i)) for i in range(3)])]
    decisions = []
    for i in range(count):
        missing = (i//3) % 3 if i % 3 == 0 else None
        crash = i % 6 == 0
        all_nodes = i % 9 == 6
        when = (60_000 if week else 2500)*i
        commitment = sha(("set", i))
        event, content = sha(("event", i)), sha(("body", i))
        rows.append(dict(kind="sample", seq=i+1, writer=(i+int(missing == i%3))%3,
                         outage=missing, crash=crash, fleet=all_nodes,
                         started_ms=when, ended_ms=when+(1 if week else 500), converge_ms=1 if week else 25,
                         bytes=200+i, event=event, content=content,
                         peers=[[i+1, commitment] for _ in range(3)]))
        decisions.append((event, content))
    rows.append(dict(kind="finish", stopped=False, elapsed_ms=seconds*1000, decision_digest=commitment,
                     checked_at=1001+seconds,
                     history_roots=[sha(decisions)]*4, decision_pages=sha("pages"), projection=sha("view"),
                     recovered_bytes=400, backup_bytes=100, wrong_owner_rejected=True))
    if not legacy:
        rows[0].update(clock="CLOCK_BOOTTIME", wall_ms=1_000_000)
        for item in rows[1:-1]:
            item.update(continuous_ms=item["ended_ms"], wall_ms=1_000_000+item["ended_ms"])
        checked = (seconds+1)*1000
        rows[-1].update(continuous_ms=checked, verified_ms=checked, wall_ms=1_000_000+checked)
    return rows


def pause(rows, index, milliseconds):
    """Model a suspension with no advance in active uptime."""
    for row in rows[index:]:
        row["continuous_ms"] += milliseconds
        row["wall_ms"] += milliseconds
    rows[-1]["checked_at"] = rows[-1]["wall_ms"]//1000


class TraceEvidence(unittest.TestCase):
    def test_rehearsal_requires_explicit_short_mode(self):
        report = short_trace()
        with self.assertRaises(ValueError):
            summarize(report, BINARY)
        result = summarize(report, BINARY, allow_short=True)
        self.assertEqual(result["result"], "short rehearsal")
        self.assertFalse(result["release_eligible"])
        self.assertEqual(result["verification_ms"], 1000)
        self.assertEqual(result["continuous_ms"], 31000)
        self.assertEqual(result["suspended_ms"], 0)
        self.assertEqual(result["interruptions"], [])
        self.assertEqual(result["decisions"], 12)
        self.assertEqual(result["disruptions"], 4)
        self.assertEqual(result["full_restarts"], 1)
        self.assertEqual(result["peak_bytes"], 211)
        self.assertEqual(result["growth_at_peak_bytes"], 88)
        self.assertEqual(result["max_disrupted_round_ms"], 500)
        self.assertEqual(result["max_convergence_ms"], 25)
        self.assertEqual(result["p95_disrupted_round_ms"], 500)
        with self.assertRaises(ValueError):
            summarize(report, sha("changed binary"), allow_short=True)

    def test_rejects_missing_recovery_and_altered_operation(self):
        clean = short_trace()
        invalid = [
            clean[:-1], clean[1:], clean[:5]+clean[6:], clean+clean[-1:],
            clean[:4]+clean[5:6]+clean[4:5]+clean[6:],
        ]
        for index, field, mutation in [
                (0, "peers", [sha("repeat")]*3), (0, "seconds", 604800), (0, "format", "other"),
                (1, "fleet", True), (1, "writer", 0), (1, "crash", False), (1, "outage", False),
                (2, "outage", 1), (2, "event", clean[1]["event"]), (2, "content", clean[1]["content"]),
                (2, "started_ms", 500), (3, "converge_ms", -1), (4, "bytes", 1 << 32),
                (4, "peers", clean[3]["peers"]), (4, "peers", clean[4]["peers"][:2]),
                (4, "ended_ms", float("nan")), (5, "unapproved_field", "unexpected"),
                (6, "seq", True), (7, "fleet", False), (-1, "stopped", True),
                (-1, "wrong_owner_rejected", False), (-1, "history_roots", clean[-1]["history_roots"][:3]),
                (-1, "history_roots", [sha("different")]*4), (-1, "elapsed_ms", 29_999),
                (-1, "elapsed_ms", 700_000_000), (-1, "backup_bytes", 0), (-1, "recovered_bytes", 1 << 33),
                (-1, "checked_at", 902), (-1, "checked_at", 1999)]:
            changed = deepcopy(clean)
            changed[index][field] = mutation
            invalid.append(changed)
        mismatch = deepcopy(clean)
        mismatch[3]["peers"][1][1] = sha("partition")
        invalid.append(mismatch)
        for i, bad in enumerate(invalid):
            with self.subTest(case=i), self.assertRaises(ValueError):
                summarize(bad, BINARY, allow_short=True)

    def test_receipt_and_canonical_files(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d)/"trace"
            items = short_trace()
            raw = b"".join(canonical(item)+b"\n" for item in items)
            receipt = hashlib.sha256(raw).hexdigest()
            path.write_bytes(raw)
            self.assertEqual(list(trace(path, receipt)), items)
            with self.assertRaises(ValueError):
                list(trace(path, sha("wrong receipt")))
            for bad in (raw[:-1], b" "+raw, b" "+raw+b" "*4096, raw.replace(b"{", b'{"x":0,"x":1,', 1)):
                path.write_bytes(bad)
                with self.assertRaises(ValueError):
                    list(trace(path, hashlib.sha256(bad).hexdigest()))

    def test_schedule_rejects_overly_large_or_unbounded_runs(self):
        schedule(604800, 60, 15, 256)
        for invalid in [(604801,60,15,256), (604800,1,1,256), (30,0,1,256),
                        (30,1,0,256), (30,1,15,256), (30,1,1,1025)]:
            with self.assertRaises(ValueError):
                schedule(*invalid)

    def test_only_complete_uninterrupted_v2_week_has_release_credit(self):
        report = short_trace(week=True)
        accepted = summarize(report, BINARY)
        self.assertTrue(accepted["release_eligible"])
        self.assertEqual(accepted["result"], "seven-day local run")
        self.assertFalse(summarize(report, BINARY, recovery_only=True)["release_eligible"])
        pause(report, 40, 45_000)
        with self.assertRaises(ContinuityError):
            summarize(report, BINARY, allow_short=True)
        recovery = summarize(report, BINARY, recovery_only=True)
        self.assertFalse(recovery["release_eligible"])
        self.assertEqual(recovery["decisions"], 10_080)
        self.assertEqual(recovery["history_root"], accepted["history_root"])

    def test_legacy_endpoint_trace_and_unattributed_clock_difference(self):
        old = short_trace(legacy=True)
        report = summarize(old, BINARY, allow_short=True)
        self.assertEqual(report["result"], "short rehearsal")
        self.assertIsNone(report["suspended_ms"])
        self.assertIsNone(report["verification_ms"])
        with self.assertRaises(ValueError):
            summarize(old, BINARY)
        old[-1]["checked_at"] += 727
        with self.assertRaises(ContinuityError):
            summarize(old, BINARY, allow_short=True)
        report = summarize(old, BINARY, recovery_only=True)
        self.assertEqual(report["interruptions"], ["wall and observed duration differ"])
        self.assertEqual(report["wall_difference_ms"], 728_000)
        self.assertFalse(report["release_eligible"])

    def test_legacy_week_retains_its_bounds_without_certifying_continuity(self):
        data = short_trace(legacy=True, week=True)
        verified = summarize(data, BINARY)
        self.assertEqual(verified["result"], "legacy seven-day run")
        self.assertFalse(verified["release_eligible"])
        for seconds, ok in [(-3, False), (-2, True), (300, True), (301, False)]:
            data[-1]["checked_at"] = data[0]["started_at"]+WEEK+seconds
            with self.subTest(wall_offset=seconds):
                if ok:
                    self.assertFalse(summarize(data, BINARY)["release_eligible"])
                else:
                    with self.assertRaises(ContinuityError):
                        summarize(data, BINARY)

    def test_host_sleep_inside_former_five_minute_grace_still_disqualifies(self):
        for index in (1, 7, -1):
            data = short_trace()
            pause(data, index, 12_000)
            with self.subTest(index=index), self.assertRaises(ContinuityError) as refusal:
                summarize(data, BINARY, allow_short=True)
            report = summarize(data, BINARY, recovery_only=True)
            self.assertEqual(refusal.exception.report, report)
            self.assertEqual(report["seconds"], 30)
            self.assertEqual(report["verification_ms"], 1000)
            self.assertEqual(report["wall_elapsed_ms"], 43_000)
            self.assertEqual(report["suspended_ms"], 12_000)
            self.assertEqual(report["suspension_windows"], 1)
            self.assertEqual(report["interruptions"], ["host suspension"])
            self.assertFalse(report["release_eligible"])

    def test_multiple_sleeps_and_later_clock_correction(self):
        data = short_trace()
        pause(data, 5, 720_000)
        pause(data, 8, 27_000)
        # Correcting the wall clock cannot erase the continuous-time jump.
        data[-1].update(wall_ms=1_031_000, checked_at=1031)
        with self.assertRaises(ContinuityError):
            summarize(data, BINARY, allow_short=True)
        report = summarize(data, BINARY, recovery_only=True)
        self.assertEqual(report["suspended_ms"], 747_000)
        self.assertEqual(report["suspension_windows"], 2)
        self.assertIn("wall-clock discontinuity", report["interruptions"])

    def test_reading_granularity_is_bounded_across_the_whole_run(self):
        data = short_trace()
        pause(data, 1, 4)
        self.assertEqual(summarize(data, BINARY, allow_short=True)["suspended_ms"], 0)
        pause(data, 3, 1)
        with self.assertRaises(ContinuityError):
            summarize(data, BINARY, allow_short=True)
        report = summarize(data, BINARY, recovery_only=True)
        self.assertEqual(report["suspension_windows"], 1)
        self.assertEqual(report["suspended_ms"], 5)

    def test_clock_change_and_slow_verification_are_distinct_from_sleep(self):
        jump = short_trace()
        jump[3]["wall_ms"] += 3_000
        slow = short_trace()
        slow[-1].update(verified_ms=331_000, continuous_ms=331_000, wall_ms=1_331_000,
                        checked_at=1331)
        for rows, expected in [(jump, "wall-clock discontinuity"), (slow, "recovery exceeded five minutes")]:
            with self.subTest(reason=expected), self.assertRaises(ContinuityError) as result:
                summarize(rows, BINARY, allow_short=True)
            self.assertIn(expected, result.exception.report["interruptions"])
            self.assertEqual(result.exception.report["suspended_ms"], 0)

    def test_recovery_never_waives_sample_or_restore_evidence(self):
        for i, key, value in [
                (0, "clock", "CLOCK_REALTIME"), (0, "wall_ms", 1000),
                (1, "continuous_ms", False), (4, "continuous_ms", 17),
                (7, "continuous_ms", 800_000), (8, "wall_ms", True),
                (6, "event", "0"*64), (6, "outage", True), (-1, "verified_ms", 1),
                (-1, "checked_at", 1060), (-1, "stopped", True),
                (-1, "wrong_owner_rejected", False), (-1, "history_roots", [sha("other")]*4)]:
            data = short_trace()
            pause(data, 3, 720_000)
            data[i][key] = value
            with self.subTest(i=i, key=key), self.assertRaises(ValueError):
                summarize(data, BINARY, recovery_only=True)
        for i in (0, 3, -1):
            data = short_trace()
            del data[i]["wall_ms"]
            with self.assertRaises(ValueError):
                summarize(data, BINARY, recovery_only=True)

    def test_elapsed_pair_uses_monotonic_origin_and_retries_delayed_samples(self):
        clock = HostClock.__new__(HostClock)
        clock.source = 123
        with patch("verify_core_soak.time.monotonic_ns", side_effect=[
                0, 2_000_000, 5_000_000, 5_000_003, 10_000_000, 10_000_001]), \
             patch("verify_core_soak.time.clock_gettime_ns", side_effect=[0, 505_000_000, 2_510_000_000]), \
             patch("verify_core_soak.time.time_ns", side_effect=[0, 1_005_000_000, 3_010_000_000]):
            self.assertEqual(clock.begin(0), 1000)
            self.assertEqual(clock.elapsed(), (10, 2010, 3010))
        with patch("verify_core_soak.time.monotonic_ns", side_effect=[0, 3_000_000]*8), \
             patch("verify_core_soak.time.clock_gettime_ns", return_value=0):
            with self.assertRaises(RuntimeError):
                clock.sample()

    def test_clock_selection_cannot_substitute_adjustable_wall_time(self):
        for host, source in [("darwin", "CLOCK_MONOTONIC_RAW"), ("linux", "CLOCK_BOOTTIME")]:
            with self.subTest(host=host), patch("sys.platform", host), \
                 patch("verify_core_soak.time."+source, 19, create=True):
                clock = HostClock()
                self.assertEqual((clock.name, clock.source), (source, 19))
        with patch("sys.platform", "unsupported"), self.assertRaises(ValueError):
            HostClock()
        with patch("sys.platform", "linux"), \
             patch("verify_core_soak.time.CLOCK_BOOTTIME", None, create=True), self.assertRaises(ValueError):
            HostClock()

    def test_recovery_cli_requires_independent_pin_and_never_passes_strict_check(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary, report = root/"file", root/"record"
            binary.write_bytes(b"only the integrity check reads this")
            items = short_trace()
            items[0]["binary"] = hashlib.sha256(binary.read_bytes()).hexdigest()
            pause(items, 3, 13_000)
            raw = b"".join(canonical(item)+b"\n" for item in items)
            report.write_bytes(raw)
            pin = hashlib.sha256(raw).hexdigest()
            script = Path(__file__).with_name("verify_core_soak.py").resolve()

            def cli(op, receipt, *extra):
                return subprocess.run([sys.executable, "-IB", script, op, "--report", report,
                                      "--binary", binary, "--sha256", receipt, *extra],
                                      cwd=root, capture_output=True, text=True, timeout=10)

            denied = cli("check", pin, "--allow-short")
            self.assertEqual(denied.returncode, 1)
            passed = cli("recovery", pin)
            self.assertEqual(passed.returncode, 0, passed.stderr)
            outcome = json.loads(passed.stdout)
            self.assertEqual(outcome["result"], "verified recovery only")
            self.assertFalse(outcome["release_eligible"])
            self.assertEqual(outcome["trace_sha256"], pin)
            self.assertNotEqual(cli("recovery", sha("other")).returncode, 0)
