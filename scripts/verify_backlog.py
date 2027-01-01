#!/usr/bin/env python3
"""Exercise a stream of objectives on an isolated offline, single-slot installation.

Use the full package with the local models already installed. No checkout,
login, model download, clock override or extra execution grant is needed.
"""
import argparse
import json
import math
import re
import tempfile
import time
from pathlib import Path

from fleet_soak import require
from soak import Node
from team_series import counters
from verify_install import add_activity_option, verify_limits

WRITER = "qwen3-0.6b-q8"
READERS = ("qwen2.5-coder-1.5b-q4", "qwen3-1.7b-q8", "qwen3-4b-q4")
ROUTES = (
    ("Sunrise", "Alder", "Birch"), ("Moonrise", "Birch", "Cedar"),
    ("Starlight", "Cedar", "Willow"), ("Daybreak", "Willow", "Ash"),
    ("Aurora", "Ash", "Linden"), ("Comet", "Linden", "Pine"),
    ("Solstice", "Pine", "Elm"),
)


def submit(node, project, route, priority="directed"):
    train, origin, destination = route
    title = (f"Write a short station notice for the {train} express train from "
             f"{origin} station to {destination} station. Use only the supplied facts.")
    return node.rpc("objective", project=project, title=title, priority=priority)["objective"]


def create(node, name, reviewers, while_active):
    spec = dict(version=1, name=name, vision="Write accurate passenger notices for a railway.",
                allowed_providers=["local"], publish=False)
    project = node.rpc("create", spec=spec)["project"]
    node.rpc("pause", project=project, paused=True)
    current = node.rpc("status", project=project)
    team = [dict(model=WRITER, skills=["draft", "classify"], gpu=False)]
    if reviewers:
        team.extend(dict(model=model, skills=["review"], gpu=False) for model in READERS)
    require({i["model"] for i in team} <= set(current["installed"]),
            "Use a full offline installation with the four local models already present")
    node.rpc("setup_team", project=project, team=team, roots={}, validation=True,
             approved_spec=current["spec_hash"], while_active=while_active)
    return project


def check_notice(route, text, candidate):
    train, origin, destination = (s.lower() for s in route)
    words = re.findall(r"\w+", text.lower())
    require(train in words and origin in words and destination in words
            and words.index(origin) < words.index(destination), "Missing train or incorrect direction")
    others = {name.lower() for route in ROUTES for name in route} - {train, origin, destination}
    require(not others.intersection(words) and not any(c.isnumeric() for c in text)
            and "write a short" not in text.lower() and "supplied facts" not in text.lower(),
            "Mixed route, invented figures or echoed assignment")
    return verify_votes(text, candidate)


def verify_votes(text, candidate):
    votes = candidate["reviews"]
    require(candidate["published"] and candidate["authors"] and 2 <= len(votes) <= 3,
            "Unapproved or unattributed notice")
    for reviewer, vote in votes.items():
        comment, quote, source = vote["evidence"].rpartition("\n\n“")
        require(reviewer == vote["reviewer"] and reviewer not in candidate["authors"]
                and not vote["blocking"]
                and vote["weight"] == candidate["weights"].get(reviewer, 1000)
                and comment.strip() and quote and source == text.strip() + "”",
                "Review failed independence, weight or citation checks")
    approved = [v for v in votes.values() if v["approve"]]
    require(len(approved) >= 2 and 3 * sum(v["weight"] for v in approved)
            >= 2 * sum(v["weight"] for v in votes.values()), "Insufficient approvals")
    return len(approved)


def verify_documents(node, status, routes, check_text=check_notice):
    view = status["view"]
    project = view["project"]
    tasks = list(view["tasks"].values())
    require(len(tasks) == len(routes) and {t["objective"] for t in tasks} == set(routes),
            "Missing or duplicate task")
    approvals = 0
    completed_text = {}
    for task in tasks:
        candidate = view["candidates"][task["accepted"]]
        require(candidate["id"] == task["accepted"] and candidate["task"] == task["id"]
                and candidate["spec"] == status["spec_hash"] and not candidate["reopened"]
                and not candidate.get("invalidated_by") and len(candidate["checks"]) == 1,
                "Document belongs to a different task or lacks a scope check")
        check = candidate["checks"][0]
        scope = node.rpc("evidence", project=project, object=check["proof"])
        require(check["check"] == "scope" and check["passed"] and scope == dict(
            check="scope", accepted=True, spec=status["spec_hash"],
            artifact=candidate["artifact"], task=task["id"]), "Invalid check evidence")
        text = node.rpc("evidence", project=project, object=candidate["artifact"])["summary"]
        approvals += check_text(routes[task["objective"]], text, candidate)
        completed_text[text.strip().casefold()] = task["id"]
    # Every route in this fixture is distinct. A later correction must not
    # hide reviews spent approving a copy of a different task's notice.
    for candidate in view["candidates"].values():
        task = candidate["task"]
        if candidate["id"] == view["tasks"][task]["accepted"] or not candidate["reviews"]:
            continue
        text = node.rpc("evidence", project=project, object=candidate["artifact"])["summary"]
        origin = completed_text.get(text.strip().casefold())
        require(origin is None or origin == task, "A copy from another objective reached review")
    return approvals


def verify_call_records(status, completed, approvals):
    """Compare the device's measurements to the independently counted results."""
    counts = {"implementation": 0, "review": 0}
    for row in status["model_usage"]:
        kind = {"Implementing": "implementation", "Reviewing": "review"}.get(row["activity"])
        outcome = row.get("outcomes")
        if not kind:
            require(outcome is None, "Setup or planning received outcome credit")
            continue
        require(outcome and outcome["kind"] == kind, "No outcome record for this activity")
        success, assessed = outcome["successful"], outcome["assessed"]
        require(0 <= success <= assessed <= row["calls"], "Work exceeds recorded calls")
        counts[kind] += success
        rate = outcome["per_100_calls"]
        require((rate is None and not assessed) or
                (assessed and rate is not None and math.isclose(rate, 100 * success / row["calls"])),
                "Incorrect rate per 100 calls")
        tokens = outcome["tokens_per_success"]
        if success and not row["unreported"]:
            require(tokens is not None and math.isclose(tokens, (row["input"] + row["output"]) / success),
                    "Incorrect token cost")
        else:
            require(tokens is None, "Estimated missing token usage")
    require(counts == dict(implementation=completed, review=approvals),
            "Call measurements disagree with the evidence")


def describe_hold(view, task):
    # This fixture creates its own synthetic notices. Preserve the reason
    # before its temporary profile is removed. Never print an unrelated task.
    attempts = [a for a in view["attempts"].values() if a["task"] == task["id"]]
    proposals = []
    for candidate in view["candidates"].values():
        if candidate["task"] != task["id"]:
            continue
        proposals.append({
            "checks_failed": [c["check"] for c in candidate["checks"] if not c["passed"]],
            "reviews": [dict(model=view["agents"][key]["model"], blocking=v["blocking"],
                             approved=v["approve"], evidence=v["evidence"][:384])
                        for key, v in candidate["reviews"].items()],
        })
    return json.dumps(dict(question=task["question"], title=task["work"]["title"],
                           failures=sum(bool(a["failure"]) for a in attempts),
                           interruptions=sum(a["suspended"] for a in attempts),
                           proposals=proposals))


def verify_recap(node, projects, active_items):
    """Check that independent review needs survive unrelated work and local acknowledgement."""
    solo, active, held = projects
    report = node.rpc("recap", include_read=True)
    require(report["projects"] == 3 and report["total"] == len(active_items) + 3
            and report["attention"] == 1 and report["next"] is None,
            "The recap lost an objective or raised an unrelated alert")
    rows = report["items"]
    missing = rows[0]
    require(missing["project"] == solo and missing["phase"] == "reviewer_shortage"
            and missing["attention"] and missing["review"]["required"] == 2
            and missing["review"]["eligible"] == 0,
            "The single writer appeared to have independent review capacity")
    require(sum(i["project"] == held and i["paused"] for i in rows) == 2,
            "The paused requests disappeared from the recap")
    accepted = {i["objective"] for i in rows
                if i["project"] == active and i["phase"] == "accepted"
                and i["counts"]["integrated"] == 0 and i["counts"]["reviews"] >= 2}
    require(accepted == set(active_items),
            "A document lacks reviews or was reported as a repository integration")
    return report


def run(node, args):
    started = time.monotonic()
    limits = node.rpc("status")["contribution"]
    require(limits["slots"] == 1, "Expected a new one-slot node")
    solo = create(node, "First draft", False, args.while_active)
    active = create(node, "Regional notices", True, args.while_active)
    held = create(node, "Paused services", True, args.while_active)
    projects = (solo, active, held)
    submit(node, solo, ("Dawn", "Pear", "Orchard"), "critical")
    submit(node, held, ("Meteor", "Grove", "Spruce"), "critical")
    submit(node, held, ("Dusk", "Bay", "Lake"))
    routes = {submit(node, active, r): r for r in ROUTES[:5]}
    node.rpc("pause", project=solo, paused=False)
    node.rpc("pause", project=active, paused=False)
    last = None
    errors = set()
    while time.monotonic() - started < args.timeout:
        blocked, work, paused = snapshots = [node.rpc("status", project=p) for p in projects]
        for p, state in zip(projects, snapshots, strict=True):
            view = state["view"]
            verify_limits(limits, state["contribution"], args.while_active)
            require(view["project"] == p and not view["spec"]["repos"] and not view["spec"]["publish"]
                    and not state["accounts"] and all(b["provider"] == "local" for b in state["bindings"]),
                    "An unexpected project, repository or billing account was involved")
            for item in state["activity"]:
                if item["error"] and item["message"] not in errors:
                    errors.add(item["message"])
                    print("Recovery", item["message"][:240], flush=True)
            for task in view["tasks"].values():
                if task["question"]:
                    raise RuntimeError(describe_hold(view, task))
        require(paused["view"]["paused"] and not paused["view"]["tasks"]
                and len(paused["view"]["objectives"]) == 2 and not paused["model_usage"],
                "A paused project ran")
        require(not any(c["reviews"] for c in blocked["view"]["candidates"].values()),
                "Review authority crossed project boundaries")
        waiting = list(blocked["states"].values()) == ["review"]
        done = list(work["states"].values()).count("completed")
        progress = (waiting, done, work["blocked"], [j["label"] for j in work["jobs"]])
        if progress != last:
            print(round(time.monotonic() - started, 1), progress, flush=True)
            last = progress
        if len(routes) == 5 and work["view"]["attempts"] and any(
                j["project"] == active and j["label"] == "Implementing" for j in work["jobs"]):
            for route in ROUTES[5:]:
                routes[submit(node, active, route)] = route
            print("Submitted two more objectives during implementation", flush=True)
        if done == len(routes) and not work["jobs"] and waiting:
            require(len(routes) == len(ROUTES), "Did not observe a live writer")
            break
        time.sleep(0.7)
    else:
        raise RuntimeError(f"Timed out before all eligible objectives completed. Last state {last}")
    before = verify_documents(node, work, routes)
    verify_call_records(work, done, before)
    recap = verify_recap(node, projects, routes)
    marked = node.rpc("recap", include_read=True, mark_seen=recap["revision"])
    require(marked["marked"] == recap["total"], "Local recap acknowledgement failed")
    node.stop(crash=True)
    node.start()
    require(verify_recap(node, projects, routes)["changed"] == 0,
            "A restart lost the local acknowledgement or changed a decision")
    for p, previous in zip(projects, snapshots, strict=True):
        restored = node.rpc("status", project=p)
        require(restored["view"] == previous["view"] and restored["states"] == previous["states"],
                "Restart changed a project or lost a result")
        if p == active:
            require(verify_documents(node, restored, routes) == before, "Review receipts changed")
            verify_call_records(restored, done, before)
    node.rpc("stop_local")
    print(json.dumps(dict(result="passed", elapsed=round(time.monotonic() - started, 2),
                          completed=done, awaiting_review=1, paused=2, approvals=before,
                          recap_seen=marked["marked"],
                          active=counters(work), pending=counters(blocked))), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="Full packaged kithraild")
    parser.add_argument("--timeout", type=int, default=5400, help="Maximum trial duration in seconds")
    add_activity_option(parser)
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("Choose a positive deadline")
    with tempfile.TemporaryDirectory(prefix="kr-backlog-") as folder:
        node = Node(Path(folder).resolve(), args.binary.resolve(strict=True), "test", mode="offline")
        try:
            run(node, args)
        finally:
            node.stop()


if __name__ == "__main__":
    main()
