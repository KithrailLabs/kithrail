#!/usr/bin/env python3
"""Record and independently check a bounded three-process Core reliability run.

This uses the ordinary signed replication and encrypted recovery paths. The
trace omits correspondence, note text, credentials, files and raw device IDs.
A separately saved SHA-256 receipt detects changes to the file. Duration and
machine-local measurements still require trust in the executing test host.

Use check to test the duration and recovery requirements together. The
separate recovery command verifies the data after an interruption without
granting the run any uninterrupted-duration credit.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
from soak import private_home, run


WEEK = 7 * 86_400
MAX_STEPS = 12_000
MAX_BYTES = 16 * 1024 * 1024
LEGACY_FORMAT = "kithrail-core/three-local-peers/v1"
FORMAT = "kithrail-core/three-local-peers/v2"
CLOCKS = {"darwin": "CLOCK_MONOTONIC_RAW", "linux": "CLOCK_BOOTTIME"}
NS_PER_MS = 1_000_000
# Two paired readings, each bounded to 1 ms, plus integer rounding.
CLOCK_SKEW_MS = 4
ROOT = Path(__file__).resolve().parents[1]


def require(condition, message):
    if not condition:
        raise ValueError(message)


def number(value, low=0, high=2**63-1):
    require(type(value) is int and low <= value <= high, "Invalid integer or measurement outside limits")
    return value


def identifier(value):
    require(isinstance(value, str) and re.fullmatch("[a-f0-9]{64}", value)
            and value != "0" * 64, "Invalid digest")
    return value


def keys(data, names):
    require(type(data) is dict and set(data) == set(names.split()), "Unexpected or missing evidence field")


def canonical(data):
    return json.dumps(data, separators=(",", ":"), sort_keys=True, allow_nan=False).encode()


def sha(data):
    return hashlib.sha256(canonical(data)).hexdigest()


def file_sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def schedule(seconds, interval, disrupt, mib):
    number(seconds, 3, WEEK)
    number(interval, 1, 60)
    number(disrupt, 1, 60)
    number(mib, 32, 1024)
    require(math.ceil(seconds / interval) <= MAX_STEPS,
            "Too many rounds. Use at least a 51-second interval for a week")
    require(seconds >= 3 * interval * disrupt, "Allow time for at least three disruptions")


def millis(s):
    return int(s * 1000)


class HostClock:
    """Compare differences only. Never record a boot time or absolute uptime."""

    def __init__(self):
        self.name = CLOCKS.get(sys.platform)
        self.source = getattr(time, self.name, None) if self.name else None
        require(self.source is not None, "A suspend-aware macOS or Linux clock is required")

    def sample(self):
        # A delayed read on a busy host must not look like a sleep interval.
        for _ in range(8):
            active = time.monotonic_ns()
            continuous = time.clock_gettime_ns(self.source)
            wall = time.time_ns()
            if 0 <= time.monotonic_ns() - active <= NS_PER_MS:
                return active, continuous, wall
        raise RuntimeError("Could not obtain a bounded pair of clock readings")

    def begin(self, start):
        active, continuous, wall = self.sample()
        # The driver records its monotonic start just before scanning the
        # initial store. Give all three measurements that same origin.
        self.active = int(start * 1_000_000_000)
        initial = active - self.active
        self.continuous = continuous - initial
        return (wall - initial) // NS_PER_MS

    def elapsed(self):
        active, continuous, wall = self.sample()
        return ((active - self.active) // NS_PER_MS,
                (continuous - self.continuous) // NS_PER_MS, wall // NS_PER_MS)


class Recorder:
    def __init__(self, args, stream):
        self.args = args
        self.stream = stream
        self.history_roots = []
        self.expected = []
        self.latest = None
        self.rejected = False
        self.clock = HostClock()

    def write(self, data):
        raw = canonical(data) + b"\n"
        require(len(raw) <= 2048 and self.stream.tell()+len(raw) <= MAX_BYTES, "Evidence budget reached")
        self.stream.write(raw)
        self.stream.flush()
        if data.get("outage") is not None or data["kind"] != "sample":
            os.fsync(self.stream.fileno())

    def check_size(self, current):
        require(0 < current <= self.args.max_mib * 1048576, "Profile and recovery disk ceiling exceeded")

    def begin(self, binary, nodes, start, baseline):
        self.start = start
        wall = self.clock.begin(start)
        self.check_size(baseline)
        self.write(dict(kind="start", format=FORMAT, binary=file_sha(binary), started_at=wall//1000,
                        clock=self.clock.name, wall_ms=wall,
                        peers=[sha(n.device["id"]) for n in nodes], initial_bytes=baseline,
                        seconds=self.args.seconds, interval=self.args.interval,
                        disrupt_every=self.args.disrupt_every, max_mib=self.args.max_mib))

    def observe(self, states):
        for state in states:
            require(state["network"] and state["loopback_only"], "A peer escaped loopback scope")
            require(not state["bindings"] and not state["accounts"] and not state["jobs"]
                    and not state["contribution"]["enabled"], "Unrequested work or financial exposure")
        self.latest = [(s["decision_count"], s["decision_digest"]) for s in states]
        self.head = states[0]["view"]["knowledge"]

    def step(self, began, writer, outage, crash, fleet, note, wait, size):
        self.check_size(size)
        finished, continuous, wall = self.clock.elapsed()
        matches = [k for k, actual in self.head.items() if actual == note]
        require(len(matches) == 1, "The new decision differs from the submitted text")
        self.expected.append((matches[0], sha(note)))
        self.write(dict(kind="sample", seq=len(self.expected), writer=writer, outage=outage,
                        crash=crash, fleet=fleet, started_ms=millis(began-self.start),
                        ended_ms=finished, continuous_ms=continuous, wall_ms=wall,
                        converge_ms=millis(wait), bytes=size,
                        event=matches[0], content=sha(note), peers=self.latest))

    def history(self, records):
        obtained = [(key, sha(note)) for key, note in reversed(records)]
        require(obtained == self.expected, "The paginated history differs from the submitted decisions")
        self.history_roots.append(sha(obtained))

    def reject_wrong_owner(self, binary, root, snapshot, wrong_key):
        # The same verified executable and backup are used for the successful
        # restore below. An unrelated temporary peer must not restore them.
        result = subprocess.run([binary, "--home", root/"deny", "--key-file", wrong_key,
                                 "restore", snapshot], cwd=root, timeout=180, stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        require(result.returncode > 0, "Wrong-owner restore succeeded or the process crashed")
        self.rejected = True

    def finish(self, stopped, ended, reference, projection, restored_size, snapshot_bytes):
        self.check_size(restored_size)
        verified, continuous, wall = self.clock.elapsed()
        self.write(dict(kind="finish", stopped=stopped, elapsed_ms=millis(ended-self.start),
                        verified_ms=verified, continuous_ms=continuous,
                        wall_ms=wall, checked_at=wall//1000,
                        history_roots=self.history_roots, decision_digest=reference[0],
                        decision_pages=reference[1], projection=projection,
                        recovered_bytes=restored_size, backup_bytes=snapshot_bytes,
                        wrong_owner_rejected=self.rejected))


def trace(path, receipt):
    expected = identifier(receipt)
    h = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        for line_no, raw in enumerate(iter(lambda: stream.readline(2049), b"")):
            h.update(raw)
            size += len(raw)
            require(line_no < MAX_STEPS+2 and len(raw) <= 2048 and size <= MAX_BYTES, "Oversized trace")
            data = json.loads(raw)
            require(canonical(data)+b"\n" == raw, "Trace is truncated, ambiguous or non-canonical")
            yield data
    require(h.hexdigest() == expected, "Trace differs from the separately retained SHA-256 receipt")


class ContinuityError(ValueError):
    """The receipt and replicated data passed, but the time window did not."""

    def __init__(self, report):
        super().__init__("Unqualified duration (" + ", ".join(report["interruptions"]) + ")")
        self.report = report


class Timeline:
    def __init__(self, header):
        self.started = number(header["started_at"], 1)
        self.legacy = header["format"] == LEGACY_FORMAT
        self.clock = header.get("clock", "legacy endpoints")
        self.interruptions = []
        self.windows = 0
        self.last_window = 0
        self.suspended = 0
        self.continuous = 0
        if not self.legacy:
            require(self.clock in CLOCKS.values(), "Unrecognized suspend-aware clock")
            self.origin = self.wall = number(header["wall_ms"], 1)
            require(self.wall//1000 == self.started, "Inconsistent start time")

    def observe(self, item, active):
        if self.legacy:
            return
        continuous = number(item["continuous_ms"], self.continuous)
        wall = number(item["wall_ms"], 1)
        extra = continuous - active
        require(extra >= self.suspended-CLOCK_SKEW_MS, "Suspended time decreased")
        if extra > self.last_window+CLOCK_SKEW_MS:
            self.windows += 1
            self.last_window = extra
        self.suspended = max(self.suspended, extra)
        # A jump that later reverses must remain visible. A slow drift is
        # also checked against the original whole-run wall bounds below.
        if wall < self.wall or abs((wall-self.wall)-(continuous-self.continuous)) > 2000:
            if "wall-clock discontinuity" not in self.interruptions:
                self.interruptions.append("wall-clock discontinuity")
        self.wall, self.continuous = wall, continuous

    def finish(self, tail, elapsed):
        checked = number(tail["checked_at"], 1)
        difference = (checked-self.started)*1000-elapsed
        if self.legacy:
            timing = dict(suspended_ms=None, verification_ms=None)
        else:
            verified = number(tail["verified_ms"], elapsed)
            self.observe(tail, verified)
            require(self.wall//1000 == checked, "Inconsistent final wall time")
            if self.suspended > CLOCK_SKEW_MS:
                self.interruptions.append("host suspension")
            if verified-elapsed > 300_000:
                self.interruptions.append("recovery exceeded five minutes")
            timing = dict(continuous_ms=self.continuous, verification_ms=verified-elapsed,
                          suspended_ms=self.suspended if self.suspended > CLOCK_SKEW_MS else 0,
                          suspension_windows=self.windows, wall_elapsed_ms=self.wall-self.origin)
        if checked < self.started or not -2000 <= difference <= 300_000:
            self.interruptions.append("wall and observed duration differ")
        return dict(timing, clock=self.clock, wall_difference_ms=difference,
                    interruptions=self.interruptions)


def summarize(rows, binary, *, allow_short=False, recovery_only=False):
    rows = iter(rows)
    header = next(rows, None)
    require(type(header) is dict and header.get("format") in (FORMAT, LEGACY_FORMAT),
            "Unknown test record")
    legacy = header["format"] == LEGACY_FORMAT
    keys(header, "kind format binary started_at peers initial_bytes seconds interval disrupt_every max_mib"
         + ("" if legacy else " clock wall_ms"))
    require(header["kind"] == "start", "Missing start record")
    timeline = Timeline(header)
    require(identifier(header["binary"]) == identifier(binary), "Different Core executable")
    require(isinstance(header["peers"], list) and len(header["peers"]) == 3
            and len(set(map(identifier, header["peers"]))) == 3, "Three independent device keys required")
    seconds, interval, disrupt, mib = [header[k] for k in ("seconds", "interval", "disrupt_every", "max_mib")]
    schedule(seconds, interval, disrupt, mib)
    week = seconds == WEEK
    require(week or allow_short or recovery_only, "This is a short exercise. A seven-day record is required")
    require(not week or disrupt <= 15, "Release checks require an interruption at least every 15 rounds")
    limit = mib * 1048576
    span = seconds * 1000
    peak = initial = number(header["initial_bytes"], 1, limit)
    outstanding = []
    ids, payloads, roots = set(), set(), set()
    recoveries = []
    writers, interrupted = set(), set()
    entire = 0
    end = longest = maximum_gap = 0
    tail = None
    for item in rows:
        require(tail is None and type(item) is dict, "Unexpected data following the final recovery")
        if item.get("kind") == "finish":
            tail = item
            continue
        keys(item, "kind seq writer outage crash fleet started_ms ended_ms converge_ms bytes event content peers"
             + ("" if legacy else " continuous_ms wall_ms"))
        ix = len(outstanding)
        require(item["kind"] == "sample" and number(item["seq"], 1, MAX_STEPS) == ix+1,
                "Out-of-order decision or skipped observation")
        start = number(item["started_ms"], end, span-1)
        gap = start-end
        require((ix == 0 or gap+2 >= interval*1000) and gap <= 1000*interval+60_000,
                "Sampling gap inconsistent with the configured schedule")
        maximum_gap = max(maximum_gap, gap)
        end = number(item["ended_ms"], start, start+180_000)
        timeline.observe(item, end)
        duration = end-start
        longest = max(longest, number(item["converge_ms"], 0, min(60_000, duration+1)))
        peak = max(peak, number(item["bytes"], 1, limit))
        event, content = identifier(item["event"]), identifier(item["content"])
        require(event not in ids and content not in payloads, "Repeated decision or payload")
        ids.add(event)
        payloads.add(content)
        outstanding.append((event, content))
        peers = item["peers"]
        require(isinstance(peers, list) and len(peers) == 3, "Missing peer observation")
        for row in peers:
            require(isinstance(row, list) and len(row) == 2 and number(row[0]) == ix+1
                    and row[1] == peers[0][1], "Peers did not converge on this decision")
        digest = identifier(peers[0][1])
        require(digest not in roots, "Repeated decision set")
        roots.add(digest)
        missing = item["outage"]
        require(type(item["crash"]) is bool and type(item["fleet"]) is bool,
                "Invalid interruption indicators")
        if ix % disrupt == 0:
            n = len(recoveries)
            require(number(missing, 0, 2) == n % 3 and item["crash"] == (n % 2 == 0)
                    and item["fleet"] == ((n+1) % 3 == 0), "Missing or incorrectly rotated disruption")
            recoveries.append(duration)
            interrupted.add(missing)
            entire += int(item["fleet"])
        else:
            require(missing is None and not item["crash"] and not item["fleet"],
                    "Unexpected interruption")
        writer = number(item["writer"], 0, 2)
        require(writer == (ix+int(missing == ix%3)) % 3, "Writer could not have produced this decision")
        writers.add(writer)

    keys(tail, "kind stopped elapsed_ms checked_at history_roots decision_digest decision_pages projection "
               "recovered_bytes backup_bytes wrong_owner_rejected"
               + ("" if legacy else " verified_ms continuous_ms wall_ms"))
    elapsed = number(tail["elapsed_ms"], max(span, end), span+180_000)
    require(elapsed-end <= interval*1000+60_000 and tail["stopped"] is False,
            "Truncated duration or operator stop")
    require(entire and len(interrupted) == 3 and len(writers) == 3, "Insufficient writer or outage coverage")
    require(not week or len(outstanding) >= int(seconds/interval*0.8),
            "Fewer than 80% of nominal decisions delivered in seven days")
    require(tail["wrong_owner_rejected"] is True and tail["decision_digest"] == digest
            and tail["history_roots"] == [sha(outstanding)]*4,
            "Missing recovery evidence, mismatched history, or a wrong-device restore")
    identifier(tail["projection"])
    identifier(tail["decision_pages"])
    recovered = number(tail["recovered_bytes"], 1, limit)
    archive = number(tail["backup_bytes"], 1, recovered)
    ordered = sorted(recoveries)
    timing = timeline.finish(tail, elapsed)
    timing_failed = bool(timeline.interruptions)
    qualified = week and not (legacy or recovery_only or timing_failed)
    if recovery_only or timing_failed:
        result = "verified recovery only"
    elif week:
        result = "legacy seven-day run" if legacy else "seven-day local run"
    else:
        result = "short rehearsal"
    report = dict(result=result, format=header["format"], release_eligible=qualified,
                  started_at=timeline.started, checked_at=tail["checked_at"], seconds=elapsed/1000,
                  decisions=len(outstanding), disruptions=len(recoveries),
                  full_restarts=entire, max_observation_gap_ms=maximum_gap,
                  max_convergence_ms=longest, max_disrupted_round_ms=max(ordered),
                  p95_disrupted_round_ms=ordered[math.ceil(0.95*len(ordered))-1],
                  initial_bytes=initial, peak_bytes=peak, growth_at_peak_bytes=peak-initial,
                  recovery_bytes=recovered, backup_bytes=archive, restored_copies=1,
                  history_root=sha(outstanding), binary=header["binary"], **timing)
    if timing_failed and not recovery_only:
        raise ContinuityError(report)
    return report


def record(args):
    schedule(args.seconds, args.interval, args.disrupt_every, args.max_mib)
    if args.seconds == WEEK:
        require(args.disrupt_every <= 15, "Interrupt at least once every 15 rounds")
    temp = Path(tempfile.gettempdir()).resolve()
    for folder in (args.report.parent.resolve(), temp):
        require(folder != ROOT and ROOT not in folder.parents, "Use temporary storage outside the checkout")
    require(not args.stop_file or not args.stop_file.exists(), "Stop request already present")
    require(shutil.disk_usage(temp).free >= (args.max_mib + 256) * 1048576, "Insufficient private test capacity")
    nodes = []
    with os.fdopen(os.open(args.report, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as output:
        with tempfile.TemporaryDirectory(prefix="kr-release-") as name, private_home(name) as root:
            try:
                run(args, root, nodes, recorder=Recorder(args, output))
            finally:
                for node in nodes:
                    node.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="op", required=True)
    for op, purpose in (
        ("run", "Run an isolated exercise and check its evidence"),
        ("check", "Verify the duration, disruption schedule, history and recovery"),
        ("recovery", "Verify completed data recovery alone, without release credit"),
    ):
        cmd = sub.add_parser(op, help=purpose)
        cmd.add_argument("--binary", type=Path, required=True)
        cmd.add_argument("--report", type=Path, required=True)
        if op == "run":
            cmd.add_argument("--seconds", type=int, default=WEEK)
            cmd.add_argument("--interval", type=int, default=60)
            cmd.add_argument("--disrupt-every", type=int, default=15)
            cmd.add_argument("--max-mib", type=int, default=256)
            cmd.add_argument("--stop-file", type=Path)
        else:
            cmd.add_argument("--sha256", required=True, help="Separately saved trace digest")
        if op == "check":
            cmd.add_argument("--allow-short", action="store_true", help="Validate a rehearsal explicitly")
    args = parser.parse_args()
    require(args.binary.is_file() and not args.binary.is_symlink(), "Choose a regular executable")
    binary = file_sha(args.binary)
    if args.op == "run":
        record(args)
        receipt = file_sha(args.report)
    else:
        receipt = args.sha256
    try:
        result = summarize(trace(args.report, receipt), binary,
                           allow_short=args.op == "run" or getattr(args, "allow_short", False),
                           recovery_only=args.op == "recovery")
    except ContinuityError as problem:
        # Retain a pin for later inspection even if sleep interrupted the run.
        # This is deliberately a failure for both run and check.
        print(json.dumps(dict(problem.report, trace_sha256=receipt), sort_keys=True), flush=True)
        parser.exit(1, f"{problem}. Repeat the exercise on an uninterrupted host.\n")
    except (ValueError, RecursionError) as problem:
        parser.exit(1, f"Invalid reliability evidence. {problem}\n")
    print(json.dumps(dict(result, trace_sha256=receipt), sort_keys=True), flush=True)


if __name__ == "__main__":
    main()
