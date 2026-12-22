#!/usr/bin/env python3
"""Compare receipts from disposable network and development trials.

Checks consistency and completeness. A text file does not authenticate its
sender, prove physical isolation or certify a release.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import re
from statistics import median

from fleet_soak import builds_digest, encode, executable_digest, require, valid_release
from team_series import digest

ROLES = ("author", "validator", "reviewer")
PROJECT = ("objectives","accepted","first_pass","regressions","duplicate_attempts",
           "review_count","accurate_reviews","recovered")
LOCAL = ("tokens","calls","unreported","failures","interruptions","millis","input","output")


def duration(value):
    require(type(value) in (int, float) and 0 <= value <= 365 * 86400 and math.isfinite(value),
            "Expected a nonnegative elapsed time")
    return value


def count(value):
    require(type(value) is int and 0 <= value < 2**64, "Invalid counter")
    return value


def timings(seconds):
    """Summarize validated elapsed times without comparing wall clocks."""
    ordered = sorted(seconds)
    if not ordered:
        return None
    return dict(samples=len(ordered), median=round(median(ordered), 6),
                p95=ordered[math.ceil(len(ordered)*.95)-1], maximum=ordered[-1])


def work_measurements(rows, cycles, accepted, totals):
    # Three observers report the same outcome. A call is local to its
    # device. A missing count on any one device affects that whole cycle.
    rounds = [[rows[i, n] for i in range(3)] for n in range(1, cycles+1)]
    missing = [n for n, group in enumerate(rounds, 1)
               if any(row["local"]["unreported"] for row in group)]
    reported = totals["tokens"] / accepted if accepted else None
    return dict(
        round_seconds=timings(max(row["duration_seconds"] for row in group) for group in rounds),
        restart_seconds=timings(row["restart_seconds"] for row in rows.values()
                                if row["restart_seconds"] is not None),
        calls_with_usage=totals["calls"]-totals["unreported"],
        cycles_with_missing_usage=missing,
        # Keep the lower bound for older consumers. Only publish a full
        # rate for comparisons when every call has a token count.
        reported_tokens_per_acceptance=reported,
        tokens_per_acceptance=reported if not missing else None,
    )


def identifier(value, length=64):
    require(isinstance(value, str) and len(value) == length and re.fullmatch("[0-9a-f]+", value),
            "Invalid identifier")
    return value


def outcome(row, kind):
    require("transport_only" not in row, "Transport checks cannot certify VM or model execution")
    if kind == "work":
        require("original_reproduced" not in row, "A preflight cannot certify development")
        report = dict(candidate=identifier(row.get("candidate")),revision=identifier(row.get("revision"),40),
                      evidence_sha256=identifier(row.get("evidence_sha256")))
        # Older work logs cover validation only. Keep those readable, without
        # crediting them with a cross-peer decision check.
        if "decision_sha256" in row:
            report["decision_sha256"] = identifier(row["decision_sha256"])
        return report
    require(kind == "preflight" and row.get("original_reproduced") is True
            and not {"candidate", "evidence_sha256", "decision_sha256", "revision"}.intersection(row),
            "Expected an unmodified preflight")
    return {"original_reproduced": True}


def unique_fields(pairs):
    value = dict(pairs)
    require(len(value) == len(pairs), "Duplicate JSON field in trial log")
    return value


def valid_platform(entry):
    return all(isinstance(entry[k], str) and 0 < len(entry[k]) <= 64
               and entry[k].isprintable() and entry[k].strip() for k in ("system", "arch"))


def records(path):
    require(not path.is_symlink() and path.is_file() and path.stat().st_size < 64*1048576,
            "Provide an ordinary trial log smaller than 64 MiB")
    with path.open(encoding="utf-8") as f:
        for line in f:
            require(len(line) <= 1048576, "Oversized trial record")
            if not line.lstrip().startswith("{"):
                continue  # human pairing prompts
            entry = json.loads(line, object_pairs_hook=unique_fields)
            require(isinstance(entry, dict), "Expected structured trial record")
            yield entry


def read(path):
    rounds, final = {}, {}
    for entry in records(path):
        if entry.get("phase") != "cycle" and "result" not in entry:
            continue
        index = count(entry["index"])
        require(index < 3 and index not in final, "Unexpected role or entry after the final result")
        if "result" in entry:
            require(entry["result"] == "passed" and entry["role"] == ROLES[index],
                    "Incomplete trial or different role")
            final[index] = entry
        else:
            key = (index, count(entry["cycle"]))
            require(key not in rounds, "Duplicate cycle")
            rounds[key] = entry
    return rounds, final


BUILD_FIELDS = frozenset(("release", "daemon_sha256", "builds_sha256"))


def check_builds(end, rounds, expected, binaries=()):
    # Retain historical logs as historical data. Never mix a legacy cycle
    # with identified builds or accept a partial set as a release check.
    current = any(BUILD_FIELDS.intersection(row) for row in end.values())
    cycles = any(BUILD_FIELDS.intersection(row) for row in rounds.values())
    if not current and not cycles:
        require(expected is None and not binaries, "Missing version and executable hashes for the requested build")
        return None
    require(expected is None or valid_release(expected), "Invalid required release")
    digest = builds_digest((row["device"], row) for _, row in sorted(end.items()))
    for row in end.values():
        require(row.get("builds_sha256") == digest, "Inconsistent participant builds")
        require(expected is None or row["release"] == expected, "Trial used a different daemon release")
    for (index, _), row in rounds.items():
        require(all(row.get(k) == end[index][k] for k in BUILD_FIELDS),
                "A cycle is missing build information or used a different daemon")
    # Logs can arrive in any order. Match the operator's independent files
    # by the signed enrollment order, never a path supplied in a receipt.
    if binaries:
        require(len(binaries) in (1, len(end)) and set(end) == set(range(len(end))),
                "Supply one common daemon or one daemon per participant in index order")
        known = {path: executable_digest(path) for path in dict.fromkeys(binaries)}
        for index, row in sorted(end.items()):
            path = binaries[index if len(binaries) > 1 else 0]
            require(row["daemon_sha256"] == known[path],
                    f"Participant {index} used a different daemon binary")
    return digest


def build_details(entry):
    if "release" not in entry:
        return {}
    return dict(release=entry["release"], daemon_sha256=entry["daemon_sha256"])


def local_cpu(row, run, plan, systems, notes, required):
    """Check child process accounting against the restored trial, once per host."""
    matched = row is not None and "run" in row
    require(not required or matched, "Missing CPU measurement with a trial ID")
    if row is None:
        return None
    require(not matched or row["run"] == run, "CPU measurement belongs to a different trial")
    binary = identifier(row.get("daemon_sha256"))
    require(all(s.get("daemon_sha256") == binary for s in systems),
            "CPU measurement used a different daemon")
    require(count(row["decisions"]) == notes and
            all(count(row[k]) == plan[k] for k in ("size", "interval", "disrupt_every")),
            "CPU measurement differs from the trial schedule")
    elapsed, cpu = duration(row["elapsed"]), duration(row["cpu_seconds"])
    # The writer and catch-up durations are each rounded to hundredths.
    require(cpu > 0 and elapsed > 0 and all(
        elapsed + .011 >= s["elapsed_seconds"] + s["final_sync_seconds"] for s in systems
    ), "CPU measurement does not span the trial")
    cores, per_note = duration(row["mean_cores"]), duration(row["cpu_ms_per_decision"])
    if matched:
        consistent = cores == round(cpu / elapsed, 3) and per_note == round(cpu * 1000 / notes, 3)
    else:
        # Older drivers rounded the totals and rates independently. Allow
        # half of the final decimal place on each recorded measurement.
        consistent = (abs(cores * elapsed - cpu) <= .0005 * (cores + elapsed + 1) + 1e-8
                      and abs(per_note * notes - cpu * 1000) <= .0005 * notes + .5 + 1e-8)
    require(consistent, "CPU rates disagree with child time and decision count")
    return dict(run_matched=matched, elapsed_seconds=elapsed, cpu_seconds=cpu,
                mean_cores=cores, cpu_ms_per_decision=per_note)


def network(files, local, minimum, release=None, binaries=(), require_cpu=False):
    require(len(files) == 1 if local else 3 <= len(files) <= 8,
            "Use one log for a local rehearsal or one log per participating device")
    end, cpu = {}, None
    for path in files:
        entries = []
        for entry in records(path):
            require(cpu is None, "Only one CPU measurement is allowed at the end of a local trial")
            if entry.get("phase") == "local_cpu":
                require(local and "result" not in entry, "Expected CPU data from a local trial only")
                cpu = entry
            elif "result" in entry:
                entries.append(entry)
        require(3 <= len(entries) <= 8 if local else len(entries) == 1, "Missing or duplicate result")
        for row in entries:
            index = count(row["index"])
            require(index not in end and row.get("result") == "passed" and row.get("restored") is True
                    and row.get("local_rehearsal") is local, "Mismatched or incomplete recovery")
            end[index] = row
    n = len(end)
    require(set(end) == set(range(n)), "Missing or invalid participant index")
    builds = check_builds(end, {}, release, binaries)
    run = identifier(end[0]["run"], 32)
    history = identifier(end[0]["decisions_sha256"])
    devices = [identifier(end[i]["device"]) for i in range(n)]
    require(len(set(devices)) == n, "Repeated device identity")
    members = hashlib.sha256(encode(devices).encode()).hexdigest()
    plan = end[0]["schedule"]
    seconds, interval, every = [count(plan[k]) for k in ("seconds","interval","disrupt_every")]
    require(count(plan["protocol"]) == 2 and count(plan["size"]) == n
            and 1 <= interval <= seconds and every >= n, "Invalid network plan")
    writes = (seconds + interval - 1) // interval
    require(seconds >= minimum, "Network plan is shorter than the required interval")
    systems = []
    for i in range(n):
        row = end[i]
        require(row["run"] == run and row["members_sha256"] == members
                and row["decisions_sha256"] == history and encode(row["schedule"]) == encode(plan),
                "Participants disagree on membership, history or schedule")
        require(count(row["nodes"]) == count(row["verified_writers"]) == n
                and count(row["writes_per_participant"]) == writes
                and count(row["notes"]) == n*writes, "Missing decisions or unverified writers")
        restarts = count(row["restarts"])
        longest = duration(row["restart_seconds"])
        elapsed = duration(row["elapsed"])
        peak = count(row["peak_bytes"])
        require(elapsed >= max(seconds, minimum) and restarts == (writes+i)//every
                and bool(longest) == bool(restarts) and longest <= elapsed,
                "Restart count or elapsed time differs from schedule")
        require(0 < count(row["initial_bytes"]) <= peak <= count(row["profile_limit_bytes"])
                and count(row["worst_round_lag"]) <= n*writes, "Invalid profile or lag measurement")
        require(valid_platform(row), "Missing participant platform")
        systems.append(dict(system=row["system"],arch=row["arch"],index=i,**build_details(row),
                            elapsed_seconds=elapsed,peak_bytes=peak,restarts=restarts,
                            longest_restart_seconds=longest,worst_round_lag=row["worst_round_lag"],
                            final_sync_seconds=duration(row["final_sync_seconds"])))
    return dict(consistent=True,kind="sync",local_rehearsal=local,run=run,systems=systems,
                local_cpu=local_cpu(cpu, run, plan, systems, n*writes, require_cpu),
                builds_sha256=builds, binaries_checked=bool(binaries),
                decisions_sha256=history,notes=n*writes,restarts=sum(s["restarts"] for s in systems))


def verify(files, kind, local=False, minimum=0, require_decisions=False, release=None, binaries=(),
           require_cpu=False):
    require(not require_decisions or kind == "work", "Decision receipts require a development run")
    require(not require_cpu or (local and kind == "sync"), "CPU receipts require a local sync trial")
    count(minimum)
    if kind == "sync":
        return network(files, local, minimum, release, binaries, require_cpu)
    require(len(files) == (1 if local else 3),
            "Use three separate peer logs or --local with one rehearsal log")
    rows, end = {}, {}
    for path in files:
        rounds, final = read(path)
        require(len(final) == (3 if local else 1) and not end.keys() & final.keys()
                and {i for i,_ in rounds} == set(final), "Incomplete logs or duplicate participant")
        rows.update(rounds)
        end.update(final)
    builds = check_builds(end, rows, release, binaries)
    members = [identifier(end[i]["device"]) for i in range(3)]
    require(len(set(members)) == 3, "Device identity reused")
    cycles = count(end[0]["cycles"])
    spacing = count(end[0]["interval"])
    every = count(end[0]["restart_every"])
    require(1 <= cycles <= 90 and spacing <= 43200 and (cycles > 1 or spacing == 0)
            and every <= cycles and len(rows) == cycles*3,
            "Mismatched cycle counts or limits")
    aggregate = dict.fromkeys(PROJECT, 0)
    totals = dict.fromkeys(LOCAL, 0)
    systems = []
    chain = None
    seen = set()
    decision_cycles = 0
    for cycle in range(1,cycles+1):
        first = rows[0,cycle]
        project = identifier(first["run"],32)
        require(project not in seen, "Trial project reused")
        seen.add(project)
        result = outcome(first, kind)
        decision_cycles += int("decision_sha256" in result)
        require(decision_cycles in (0,cycle), "Inconsistent decision coverage across rounds")
        require(not require_decisions or decision_cycles == cycle, "Missing signed decision checks")
        chain = digest(chain, cycle, project, members, result)
        counts = first["project"]
        for key in PROJECT:
            aggregate[key] += count(counts[key])
        if kind == "work":
            require(counts["objectives"] == counts["accepted"] == 1 and counts["review_count"] == 2
                    and counts["first_pass"] <= 1 and counts["accurate_reviews"] <= 2,
                    "Unexpected development results")
        else:
            require(not any(counts.values()), "Preflight included development work")
        for i in range(3):
            row = rows[i,cycle]
            require(row["run"] == project and row["series_sha256"] == chain
                    and outcome(row, kind) == result and encode(row["project"]) == encode(counts),
                    "Peers disagree about a cycle, project or evidence")
            start = duration(row["started_offset"])
            if cycle == 1:
                require(start == 0, "Unexpected first start time")
            else:
                prior = rows[i,cycle-1]
                require(start + 0.03 >= prior["started_offset"] + max(spacing, prior["duration_seconds"]),
                        "Cycles overlapped or started too early")
            length = duration(row["duration_seconds"])
            require(length > 0 and count(row["bytes"]) > 0, "Missing trial duration or storage reading")
            require((row["restart_seconds"] is not None) == bool(every and cycle % every == 0),
                    "Missing or extra restart")
            if row["restart_seconds"] is not None:
                require(0 < duration(row["restart_seconds"]) <= length + 0.01,
                        "Restart time exceeds the measured cycle")
            local_stats = row["local"]
            for key in LOCAL:
                totals[key] += count(local_stats[key])
            reported_calls = local_stats["calls"] - local_stats["unreported"]
            require(local_stats["tokens"] == local_stats["input"] + local_stats["output"]
                    and 0 <= reported_calls <= local_stats["tokens"]
                    and bool(reported_calls) == bool(local_stats["tokens"])
                    and local_stats["failures"] + local_stats["interruptions"] <= local_stats["calls"]
                    and (local_stats["calls"] > 0 if kind == "work" else not any(local_stats[k] for k in LOCAL)),
                    "Unexpected model usage")
    for i, entry in sorted(end.items()):
        latest = rows[i,cycles]
        restarts = [rows[i,n]["restart_seconds"] for n in range(1,cycles+1)
                    if rows[i,n]["restart_seconds"] is not None]
        peak = count(entry["peak_bytes"])
        elapsed = duration(entry["elapsed_seconds"])
        # The driver also waits for peers after its last cycle. Idle time
        # after verified work cannot extend the measured development span.
        span = round(latest["started_offset"] + latest["duration_seconds"], 2)
        require(span >= minimum, "Measured cycles are shorter than the requested interval")
        require(valid_platform(entry), "Missing participant platform")
        require(entry["local_rehearsal"] is local and entry["series_sha256"] == chain
                and entry["run"] == latest["run"] and outcome(entry, kind) == result
                and count(entry["cycles"]) == cycles and count(entry["interval"]) == spacing
                and count(entry["restart_every"]) == every and count(entry["restarts"]) == len(restarts)
                and duration(entry["longest_restart_seconds"]) == max(restarts,default=0)
                and peak >= max(count(rows[i,n]["bytes"]) for n in range(1,cycles+1))
                and elapsed + 0.03 >= latest["started_offset"] + latest["duration_seconds"]
                and elapsed >= minimum, "Final result does not match the requested duration or cycle history")
        systems.append(dict(role=ROLES[i], system=entry["system"], arch=entry["arch"], **build_details(entry),
                            peak_bytes=peak, elapsed_seconds=elapsed, measured_seconds=span, restarts=len(restarts),
                            longest_restart_seconds=entry["longest_restart_seconds"]))
    return dict(consistent=True, kind=kind, local_rehearsal=local, cycles=cycles, systems=systems,
                builds_sha256=builds, binaries_checked=bool(binaries),
                project_totals=aggregate, usage_totals=totals, series_sha256=chain, decision_cycles=decision_cycles,
                **work_measurements(rows, cycles, aggregate["accepted"], totals))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", type=Path, nargs="+")
    parser.add_argument("--kind", choices=("work","preflight","sync"), required=True)
    parser.add_argument("--local", action="store_true", help="Require one log from a local rehearsal")
    parser.add_argument("--minimum-seconds", type=int, default=0)
    parser.add_argument("--require-release", metavar="VERSION",
                        help="Require daemon hashes and the indicated version on every participating device")
    parser.add_argument("--require-binary", action="append", type=Path, default=[], metavar="FILE",
                        help="Compare daemon bytes with the receipts. Supply one file for all peers or repeat in participant index order")
    parser.add_argument("--require-decisions", action="store_true",
                        help="Require matching plan and acceptance receipts for every development cycle")
    parser.add_argument("--require-cpu", action="store_true",
                        help="Require a child CPU measurement matching this local sync run ID")
    args = parser.parse_args()
    if args.minimum_seconds < 0:
        parser.error("Use a nonnegative minimum")
    try:
        print(json.dumps(verify(args.logs, args.kind, args.local, args.minimum_seconds,
                                args.require_decisions, args.require_release, args.require_binary,
                                args.require_cpu), indent=2))
    except (ValueError, RuntimeError, KeyError, IndexError, TypeError, OSError, OverflowError) as problem:
        parser.exit(1, f"Could not verify trial records. {problem}\n")
