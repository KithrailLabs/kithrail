#!/usr/bin/env python3
"""Run a private one-renewal maintenance trial with real local models and a real clock.

Allow over an hour. This uses a temporary offline profile and the four CPU
models in a verified installation. No downloads, reward enrollment, project
checkout or existing profile are needed. Use an independently verified copy
of this script and its sibling modules.
"""
import argparse
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from fleet_soak import require
from soak import Node
from verify_backlog import READERS, WRITER, describe_hold, verify_call_records, verify_documents, verify_votes
from verify_install import add_activity_option, verify_limits


VISION = (
    "Keep the passenger guide complete with short, plain English station notices. "
    "The Sunrise timetable notice is missing. The Sunrise train runs from Alder station to Birch station. "
    "There is no bicycle boarding notice for Millbrook. At Millbrook, passengers with bicycles use the rear carriage. "
    "Maintain one missing notice per update. Each notice must stand alone and use only its stated facts. "
    "Verify each notice against the corresponding sentence in this guide."
)
TERMS = {"count":1, "hours":3, "cooldown_hours":1}
TEAM = [{"model": WRITER, "skills":["draft", "classify"], "gpu":False}] + [
    {"model": model, "skills":["review","discover"] if model == READERS[-1] else ["review"], "gpu":False}
    for model in READERS
]


def topic(text):
    words = re.findall(r"[a-z]+", text.casefold())
    vocabulary = set(words)
    require(len(words) <= 90 and not any(c.isnumeric() for c in text)
            and not vocabulary.intersection({"fare","fee","price","payment","www","https","front",
                                             "not","no","never","missing","unavailable","write","draft"}),
            "Notice reverses a fact, echoes instructions or adds unsupported information")
    timetable = {"sunrise", "alder", "birch"}
    bicycle = {"millbrook","bicycle","bike","bicycles","bikes"}
    if (timetable <= vocabulary and vocabulary.isdisjoint(bicycle)
            and re.search(r"\balder(?: station)? (?:to|toward|towards|for) birch\b"," ".join(words))):
        return "timetable"
    if ("millbrook" in words and vocabulary.isdisjoint(timetable) and "rear" in words
            and vocabulary.intersection(bicycle - {"millbrook"})
            and vocabulary.intersection({"carriage","coach","car"})):
        return "bicycles"
    raise RuntimeError("An adopted notice mixed subjects, omitted a fact or changed direction")


def check_results(node, state, expected):
    view = state["view"]
    history = view["maintenance"]
    require(len(history) == expected and set(history) == set(view["objectives"]),
            "Expected only maintenance-originated objectives")
    subjects = set()
    notes = {}
    for objective, entry in history.items():
        note = view["knowledge"][entry["note"]]
        evidence, marker, reference = note["text"].rpartition("\n\nReference · ")
        require(marker and reference and reference in VISION and len(evidence.strip()) >= 32
                and note["title"] == view["objectives"][objective]["title"]
                and objective in note["links"] and entry["agent"] in note["links"]
                and entry["last_delivery"] > 0, "Missing accepted maintenance evidence")
        notes[objective] = note

    def check(note, text, candidate):
        subject = topic(text)
        require(subject not in subjects, "The second maintenance opportunity repeated the first")
        anchors = (("sunrise","alder","birch") if subject == "timetable" else ("millbrook","bicycle","bike"))
        require(any(word in note["text"].lower() for word in anchors),
                "Adopted work is unrelated to the originating evidence")
        subjects.add(subject)
        return verify_votes(text, candidate)

    approvals = verify_documents(node, state, notes, check)
    require(len(subjects) == expected, "Missing or duplicate delivered notice")
    verify_call_records(state, expected, approvals)
    return sorted(subjects), approvals


def check_renewal(state, predecessor, next_at):
    history = state["view"]["maintenance"]
    require(len(history) == 2 and predecessor in history, "Expected one original and one renewal")
    renewed = next(key for key in history if key != predecessor)
    link = history[renewed]["renewal"]
    window = state["maintenance"]["window"]
    require(window["used"] == 1 and window["terms"] == TERMS and link["number"] == 1
            and link["grant"] == window["revision"] and link["predecessor"] == predecessor
            and state["view"]["objectives"][renewed]["created"] >= next_at
            and state["maintenance"]["progress"]["phase"] == "exhausted",
            "Renewal ignored its predecessor, signed limit or actual cooldown")


def cooling_state(state):
    """Verify that restarting does not spend a call or replace approved work."""
    view = state["view"]
    rules = state["maintenance"]
    progress = rules["progress"]
    require(not state["jobs"] and progress["phase"] == "cooling_down"
            and progress["remaining"] == 1 and rules["window"]["used"] == 0
            and len(view["maintenance"]) == 1 and len(view["tasks"]) == 1,
            "The project ran another job before the cooldown elapsed")
    return (view["maintenance"], rules["window"], view["objectives"], view["candidates"],
            progress["earliest"], sum(row["calls"] for row in state["model_usage"]))


def setup(node, while_active):
    node.rpc("rewards", request={"action":"disable"})
    before = node.rpc("status")
    require(not before["network"] and not before["projects"] and not before["accounts"]
            and not before["contribution"]["enabled"] and before["contribution"]["slots"] == 1,
            "Expected a new offline profile")
    project = node.rpc("create",spec=dict(version=1,name="Passenger guide",vision=VISION,
                                        allowed_providers=["local"],publish=False))["project"]
    node.rpc("pause",project=project,paused=True)
    status = node.rpc("status",project=project)
    require({m["model"] for m in TEAM} <= set(status["installed"]), "Use all four preverified local weights")
    node.rpc("setup_team",project=project,team=TEAM,roots={},validation=True,
             approved_spec=status["spec_hash"],while_active=while_active)
    intent = node.rpc("renewal_window", project=project, terms=TERMS, approval=None)
    require(intent["project"] == project and intent["terms"] == TERMS, "Unexpected maintenance preview")
    node.rpc("renewal_window", project=project, terms=TERMS, approval=intent["approval"])
    node.rpc("pause",project=project,paused=False)
    return project, before["contribution"]


def run(node, args):
    started = time.monotonic()
    project, limits = setup(node,args.while_active)
    previous = None
    delivered = None
    earliest = None
    quiet = None
    latest = None
    errors = set()
    while time.monotonic()-started < args.timeout:
        state = node.rpc("status",project=project)
        view = state["view"]
        rules = state["maintenance"]
        progress = rules["progress"]
        phase = progress["phase"]
        # Empty maintenance history is omitted by the signed projection.
        suggestions = len(view.get("maintenance",{}))
        tasks = list(view["tasks"].values())
        count = sum(bool(t.get("accepted")) for t in tasks)
        elapsed = round(time.monotonic()-started,1)
        verify_limits(limits,state["contribution"],args.while_active)
        require(not state["network"] and not state["accounts"] and state["rewards"] == {"state":"disabled"}
                and all(b["provider"] == "local" for b in state["bindings"])
                and rules["local_enabled"] and rules["window"]["terms"] == TERMS
                and not view["spec"]["publish"] and not view["spec"]["repos"]
                and suggestions <= 2 and view["project"] == project and not view["paused"],
                "Escaped local-only maintenance scope or lost the signed grant")
        current = (phase,len(view["agents"]),suggestions,count,
                   tuple(sorted(state["states"].values())),tuple(j["label"] for j in state["jobs"]),state["blocked"])
        if previous != current:
            print(json.dumps(dict(elapsed=elapsed,phase=phase,models=len(view["agents"]),suggestions=current[2],
                                  completed=count,states=current[4],jobs=current[5],wait=current[6])),flush=True)
            previous = current
        for item in state["activity"]:
            if item["error"] and item["message"] not in errors:
                errors.add(item["message"])
                print(json.dumps({"elapsed":elapsed,"recovery":item["message"][:240]}),flush=True)
        for task in tasks:
            if task["question"]:
                raise RuntimeError(describe_hold(view,task))
        if progress["phase"] in ("expired","disabled","changed"):
            raise RuntimeError("The bounded trial lost its current maintenance window")
        if (rules["attempted"] and not rules.get("alternate") and not state["jobs"]
                and phase in ("waiting_for_first","ready")):
            detail = (rules.get("outcome") or {}).get("outcome","unspecified")
            raise RuntimeError(f"Idle discovery finished without an actionable new opportunity ({detail})")
        if phase == "cooling_down" and not state["jobs"] and not delivered:
            subjects, approvals = check_results(node,state,1)
            delivered = progress["predecessor"]
            earliest = progress["earliest"]
            source = view["maintenance"][delivered]
            require(earliest == source["last_delivery"]+3600 and not source.get("renewal"),
                    "Cooldown did not begin at actual integration")
            saved = cooling_state(state)
            node.stop(crash=True)
            node.start()
            after = node.rpc("status",project=project)
            require(cooling_state(after) == saved,
                    "Restart changed approved history, quota or the earliest renewal")
            print(json.dumps(dict(elapsed=elapsed,recovered=True,subjects=subjects,approvals=approvals,
                                  cooldown_seconds=3600)),flush=True)
        if delivered and state["time"] < earliest:
            require(cooling_state(state) == saved,
                    "A renewal was spent before the cooldown elapsed")
            time.sleep(min(30, max(1,earliest-state["time"])))
            continue
        if count == 2 and not state["jobs"]:
            require(delivered, "Missed the first accepted result")
            check_renewal(state,delivered,earliest)
            calls = sum(r["calls"] for r in state["model_usage"])
            if quiet is None:
                quiet = time.monotonic()
                latest = calls
            require(calls == latest, "Additional model calls continued after the allowance ended")
            if time.monotonic()-quiet >= 30:
                subjects, approvals = check_results(node,state,2)
                return dict(result="passed",elapsed=elapsed,approved_objectives=2,approvals=approvals,
                            discovered=subjects,extra_suggestions=1,forced_restarts=1,calls=calls,
                            minimum_cooldown=3600,external_accounts=0)
        else:
            quiet = None
        time.sleep(1)
    raise RuntimeError(f"Maintenance trial deadline reached at {previous}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="Verified installed kithraild")
    parser.add_argument("--timeout", type=int, default=9600)
    add_activity_option(parser)
    args = parser.parse_args()
    if not 3600 < args.timeout <= TERMS["hours"]*3600:
        parser.error("Allow over one hour and at most three hours for the real-clock exercise")
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="kr-maint-") as folder:
        root = Path(folder).resolve(strict=True)
        os.environ.clear()
        os.environ.update(HOME=str(root),CFFIXED_USER_HOME=str(root),TMPDIR=str(root),
                          PATH="/usr/bin:/bin:/usr/sbin:/sbin",GIT_CONFIG_NOSYSTEM="1",
                          GIT_CONFIG_GLOBAL="/dev/null")
        node = Node(root,binary,"worker",mode="offline")
        try:
            result = run(node,args)
        finally:
            node.stop()
        print(json.dumps(result,sort_keys=True),flush=True)


if __name__ == "__main__":
    main()
