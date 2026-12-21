#!/usr/bin/env python3
"""Measure local recovery with three concurrent writers and staggered restarts.

The loopback trial owns only temporary daemon processes and profiles. It uses
the same enrollment, signed decisions and offline restores as fleet_soak.
A round count is not a duration or evidence of independent computers.
"""
import argparse
import os
from pathlib import Path
import signal
import threading
import time

from fleet_soak import Trial, options, output, rehearse, require, sync_sample


def stagger(args, iteration, index):
    # Rotate which peer is still offline when the first one starts pulling.
    step = args.stagger_ms[iteration % len(args.stagger_ms)]
    return step * ((iteration + index) % args.size)


class RestartTrial(Trial):
    def exercise(self):
        try:
            self.run_rounds()
        except BaseException:
            self.stop.set()
            self.args.gate.abort()
            raise

    def run_rounds(self):
        self.connect()
        args = self.args
        values = []

        def converge():
            count = len(values) * args.size

            def inspect(state):
                require(state["decision_count"] <= count, "Unexpected extra decisions")
                if state["decision_count"] == count:
                    return state
            return self.until("all three decision histories", inspect)

        start = time.monotonic()
        for index in range(args.initial):
            self.write_sample(values)
            if index % 32 == 0:
                self.size()
            self.stop.wait(args.write_ms / 1000)
        seeded = converge()
        initial_seconds = time.monotonic() - start
        output(phase="seeded", index=self.index, total=seeded["decision_count"],
               elapsed=round(initial_seconds, 3))

        catchups = []
        recoveries = 0
        for iteration in range(args.restart_rounds):
            args.gate.wait()
            started = time.monotonic()
            offset = stagger(args, iteration, self.index)
            self.stop.wait(offset / 1000)
            self.write_sample(values)
            crash = time.monotonic()
            self.node.stop(crash=True)
            require(not self.stop.wait(args.outage_ms / 1000), "Trial stopped")
            self.restart()
            self.write_sample(values)
            warm = time.monotonic()
            args.gate.wait()
            together = time.monotonic()
            state = converge()
            finished = time.monotonic()
            catchups.append(finished - together)
            diagnostics = sync_sample(state, self.project)
            # Counters reset with each new process. Sample exactly once per
            # process, when all decisions are visible on this participant.
            recoveries += diagnostics["reconnects"]
            output(phase="restarted", index=self.index, iteration=iteration+1,
                   offset_ms=offset, decisions=state["decision_count"],
                   restart_seconds=round(warm-crash, 3), elapsed=round(finished-started, 3),
                   catchup=round(catchups[-1], 3), **diagnostics)
            self.size()

        args.gate.wait()
        proof = self.confirm_history(values)
        self.check_daemon()
        self.size()
        args.reports[self.index] = dict(proof=proof, builds=self.builds, **self.build,
                                        seeded=initial_seconds, peak=self.peak,
                                        worst=max(catchups), recovered=recoveries)
        args.gate.wait()


def summary(args):
    rows = args.reports
    require(len(rows) == args.size and all(rows), "Incomplete restart results")
    first = rows[0]
    for key in ("proof", "builds", "release", "daemon_sha256"):
        require(all(row[key] == first[key] for row in rows), "Inconsistent restart results")
    return dict(phase="restart_verified", local_rehearsal=True, schedule=options(args),
                decisions_sha256=first["proof"][1], release=first["release"],
                daemon_sha256=first["daemon_sha256"], builds_sha256=first["builds"],
                notes=args.size * (args.initial + 2 * args.restart_rounds),
                restarts=args.size * args.restart_rounds, restored=args.size,
                peak_bytes=max(row["peak"] for row in rows),
                seeded_seconds=round(max(row["seeded"] for row in rows), 3),
                longest_catchup=round(max(row["worst"] for row in rows), 3),
                observed_recoveries=sum(row["recovered"] for row in rows))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path, help="Trusted kithraild executable")
    parser.add_argument("--initial", type=int, default=64, help="Initial decisions per peer")
    parser.add_argument("--rounds", type=int, dest="restart_rounds", default=6)
    parser.add_argument("--deadline", type=int, default=240, help="Seconds per synchronization phase")
    parser.add_argument("--max-mib", type=int, default=192, help="Per-profile storage ceiling")
    parser.set_defaults(mode="local", size=3, stagger_ms=(0, 250, 750, 1500, 100, 500),
                        write_ms=28, outage_ms=250)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run without Python optimization to keep verification assertions active")
    if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
        parser.error("Specify a built kithraild program")
    if args.initial < 1 or args.restart_rounds < 1 or args.deadline < 15 or args.max_mib < 16:
        parser.error("Invalid initial history, round count, deadline or storage limit")
    args.binary = args.binary.resolve()
    args.gate = threading.Barrier(args.size, timeout=args.deadline)
    args.reports = [None] * args.size
    stop = threading.Event()
    os.umask(0o077)

    def cancel(*_):
        stop.set()
        args.gate.abort()
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, cancel)
    signal.signal(signal.SIGINT, cancel)
    rehearse(args, stop, trial=RestartTrial)
    output(**summary(args))


if __name__ == "__main__":
    main()
