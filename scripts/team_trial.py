#!/usr/bin/env python3
"""Run Valley Express on three disposable devices over the ordinary peer network.

The default preflight repeats the intentionally failing boarding test on each
computer. --work runs the local classifier, author, validator and two reviewers.
Use only with trusted participants. No active profile, external API, extra
download, user checkout or Git publisher credential is involved.
"""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import threading
import time

from fleet_soak import encode, enroll, output, rehearse, require
from team_series import Series, arguments, schedule, valid
from soak import Node
from verify_install import baseline_hold

ROLES = ("author", "validator", "reviewer")
WORKERS = (
    {"qwen3-0.6b-q8": "classify", "qwen2.5-coder-1.5b-q4": "implement"},
    {"qwen3-1.7b-q8": "review,assist"},
    {"qwen3-4b-q4": "review"},
)


@contextlib.contextmanager
def temporary(args):
    with tempfile.TemporaryDirectory(prefix="kr-team-") as directory:
        node = Node(Path(directory).resolve(), args.binary, "test",
                    mode="local" if args.loopback else args.mode)
        try:
            # Build our own reference on every device. Never trust a project
            # name or instructions received from a peer as the grant boundary.
            node.reference = node.rpc("create_example")["project"]
            node.rpc("pause", project=node.reference, paused=True)
            node.fixture = node.rpc("status", project=node.reference)["view"]
            yield node
        finally:
            node.stop()


def create(owner, devices, args, cycle=1):
    members = [owner.device["id"], *[d["id"] for d in devices]]
    require(len(set(members)) == 3, "Three distinct test devices are required")
    project = owner.rpc("create_example")["project"]
    owner.rpc("pause", project=project, paused=True)
    packets = []
    for device in devices:
        grant = dict(device=device, role="executor", trusted=True, expires=int(time.time())+86400)
        packets.append(owner.rpc("invite", project=project, grant=grant, ttl=3600))
    announcement = dict(run=project, phase="roster", members=members, work=args.work, version=1,
                        schedule=schedule(args, cycle))
    owner.rpc("message", project=project, channel="project", text=encode(announcement))
    return project, packets


def participants(state, owner, project, work, agreed=None):
    packets = []
    for msg in state["view"]["messages"]:
        if msg["author"] == owner and msg["channel"] == "project":
            item = json.loads(msg["text"])
            if item["phase"] == "roster":
                packets.append(item)
    if not packets:
        return None
    require(len(packets) == 1, "Conflicting team rosters")
    plan = packets[0]
    require(plan["version"] == 1 and plan["run"] == project and plan["work"] is work,
            "Run identifier or local trial mode differs")
    require(plan.get("schedule") == agreed, "Trial schedules differ")
    members = plan["members"]
    require(len(set(members)) == len(members) == 3 and members[0] == owner,
            "Expected an owner and two independent peers")
    grants = state["policy"]["grants"]
    require(set(grants) == set(members), "Membership differs from roster")
    for i, device in enumerate(members):
        grant = grants[device]
        require(grant["role"] == ("executor" if i else "owner") and grant["trusted"],
                "Incorrect authority for this trial")
        if i:
            require(time.time() < grant["expires"] <= time.time()+2*86400,
                    "Require a short-lived execution grant")
    return members


def verify_scope(state, fixture, owner, *, released=None):
    view = state["view"]
    policy = state["policy"]
    require(policy["owner"] == owner == policy["publisher"] and not policy["allow_publish"],
            "Unexpected publisher or owner")
    require(not state["accounts"] and all(b["provider"] == "local" and b["projects"] == [view["project"]]
                                          for b in state["bindings"]),
            "No external billing or providers in this trial")
    require(not view["conflicts"] and not view["spec"]["publish"], "Unexpected conflict or publication")
    require(view["snapshot"] == fixture["snapshot"], "The signed exercise inputs changed")
    require(len(view["objectives"]) == 1, "Only the embedded exercise is authorized")
    obj = next(iter(view["objectives"].values()))
    reference = next(iter(fixture["objectives"].values()))
    require(obj["title"] == reference["title"] and obj["revision"] == 1,
            "The objective differs from the local exercise")
    # IDs differ across installations. Compare the agreed goal itself so a
    # remote peer cannot add an extra continuation grant or a different check.
    local_goal = fixture.get("goals", {}).get(next(iter(fixture["objectives"])))
    expected_goals = {} if local_goal is None else {next(iter(view["objectives"])): local_goal}
    require(view.get("goals", {}) == expected_goals,
            "The goal or measurement differs from the local exercise")
    order = view.get("publication_order", [])
    if released is not None:
        # Detaching removes the local snapshot grant. The dashboard's
        # example flag intentionally goes away with it. Verify the signed
        # revision against the exact agreement made before detachment.
        require(not state["example"] and not state["replicated_input"] and not state["enrolled"]
                and not state["bindings"] and not state["jobs"] and not state["contribution"]["enabled"],
                "The exercise retained access after detachment")
        if "candidate" in released:
            winner, revision = released["candidate"], released["revision"]
            require(order == [winner] and state["gates"].get(winner) == "adopted"
                    and list(state["states"].values()) == ["completed"],
                    "Detached project lost the agreed candidate")
            change = view["candidates"][winner]
            base, = fixture["spec"]["repos"]
            receipts = change["adopted"]
            require(not change["published"] and len(receipts) == 1
                    and receipts[0]["repo"] == base["name"]
                    and receipts[0]["base"] == base["revision"]
                    and receipts[0]["commit"] == revision and revision != base["revision"],
                    "Detached project lost the original commit receipt")
            expected = dict(fixture["spec"], repos=[dict(base, revision=revision)])
            require(view["spec"] == expected, "Detached project has different checks or inputs")
            return
        require(released in ({"original_reproduced":True}, {"transport_only":True})
                and not order and not view.get("candidates"), "Unexpected preflight completion")
    if order:
        require(state["example"] and state["replicated_input"] and state["enrolled"] and len(order) == 1,
                "Expected the same completed built-in example")
    else:
        require(view["spec"] == fixture["spec"], "Scope differs from the local exercise")


def approved_proposal(state):
    """The closed exercise has just two reviewers and no operator retries."""
    ready = [key for key, gate in state["gates"].items()
             if gate == "approved" and not state["pending_evidence"].get(key)]
    require(len(ready) <= 1, "Ambiguous winning proposal")
    if ready:
        return ready[0]
    for key in state.get("preferred_candidates", {}).values():
        queue = state["review_queue"].get(key)
        if not queue or state["gates"].get(key) != "review":
            continue
        # Lack of connectivity or a busy reviewer is temporary. Only the
        # reviewing device can know that its own evidence limit was reached.
        votes = len(state["view"]["candidates"][key]["reviews"])
        needed = votes + queue["remaining"]
        require(needed <= 2, "A third independent reviewer is needed outside the trial roster")
        held = sum(bool(row.get("hold")) for row in queue["local"])
        require(needed + held <= 2, "A trial reviewer exhausted its evidence prompts")
    return None


def assess(node, project, view, candidate, members, *, adopted=False):
    """Reopen the three different proof objects before agreeing on a candidate."""
    change = view["candidates"][candidate]
    authors = change["authors"]
    agents = view["agents"]
    require({agents[a]["node"] for a in authors} == {members[0]}, "Unexpected author")
    require(change["validator"] == members[1] and not change["published"] and bool(change["adopted"]) is adopted,
            "Unexpected validator or publication")
    votes = change["reviews"]
    require(len(votes) == 2 and not set(votes).intersection(authors)
            and {agents[a]["node"] for a in votes} == set(members[1:]),
            "Reviewers must be on the two other devices")
    return validation_digest(node, project, candidate, change, report_version=2)


def validation_digest(node, project, candidate, change, *, report_version=None):
    """Verify distinct proof objects regardless of how the agents are distributed."""
    votes = change["reviews"]
    require(len(votes) == 2 and not set(votes).intersection(change["authors"]),
            "Reviewers must be independent of the authors")
    proofs = set()

    def check(items, actor):
        require(len(items) == 1 and items[0]["passed"], "Missing passing boarding check")
        proof = items[0]["proof"]
        inspected = node.rpc("evidence", project=project, object=proof, inspect=True)
        validation = inspected.get("validation")
        require(isinstance(validation, dict) and "problem" in validation and validation["problem"] is None,
                "Receipt did not validate on this device")
        evidence = inspected["report"]
        require(proof not in proofs and evidence["artifact"] == change["artifact"]
                and evidence["truncated"] is False
                and evidence["status"] == 0 and evidence["check"] == "boarding"
                and evidence.get("reviewer") == actor
                and (report_version is None or evidence["version"] == report_version),
                "Invalid, reused or unrelated check")
        proofs.add(proof)
    check(change["checks"], None)
    for actor, vote in votes.items():
        require(vote["approve"] and not vote["blocking"] and vote["evidence"].strip(),
                "No independent approval with evidence")
        check(vote["reruns"], actor)
    receipt = dict(candidate=candidate, artifact=change["artifact"], proofs=sorted(proofs))
    return hashlib.sha256(encode(receipt).encode()).hexdigest()


def decision_receipt(state, candidate):
    """Check both signed explanations before comparing the participating nodes.

    The two events are committed together locally but can arrive in separate
    sync pages. Wait for the notes before calculating the shared receipt.
    """
    view = state["view"]
    change = view["candidates"][candidate]
    task = change["task"]
    limits = state["decision_limits"]
    linked = [(key, n) for key, n in view["knowledge"].items() if task in n["links"]]
    plans = [(key, n) for key, n in linked if candidate not in n["links"]]
    approvals = [(key, n) for key, n in linked if candidate in n["links"]]
    if not plans or not approvals:
        return None
    require(len(plans) == len(approvals) == 1, "Ambiguous planning or integration decision")
    [(plan_id, plan)], [(accept_id, acceptance)] = plans, approvals
    require(all(key not in limits and note["text"].strip() for key, note in linked),
            "Historical, provisional or empty decision")
    # The final link in each note identifies the associated signed action.
    parents = set()
    for note, expected in [(plan, [task]), (acceptance, [task, candidate])]:
        links = note["links"]
        require(links[:-1] == expected and re.fullmatch("[0-9a-f]{64}", links[-1])
                and links[-1] not in {task, candidate, plan_id, accept_id},
                "Missing action link or wrong task")
        parents.add(links[-1])
    require(len(parents) == 2, "Unrelated actions cannot share a parent")
    proofs = {check["proof"] for check in change["checks"]}
    proofs.update(check["proof"] for vote in change["reviews"].values() for check in vote["reruns"])
    expected = proofs | {change["artifact"]}
    require(len(expected) == 4 and len(acceptance["evidence"]) == 4
            and set(acceptance["evidence"]) == expected, "Wrong decision evidence")
    return hashlib.sha256(encode({plan_id:plan, accept_id:acceptance}).encode()).hexdigest()


def check_bundle(folder, bundle, current, initial):
    def git(root, *args):
        result = subprocess.check_output(
            ["/usr/bin/git","-c","core.hooksPath=/dev/null",*args], cwd=root, timeout=30,
            env={"PATH":"/usr/bin:/bin", "HOME":str(folder), "GIT_CONFIG_NOSYSTEM":"1"},
            stdin=subprocess.DEVNULL, text=True)
        return result.strip()
    git(folder, "clone", "--quiet", "--bare", str(bundle), "checked.git")
    bare = folder / "checked.git"
    git(bare, "fsck", "--strict")
    require(git(bare, "rev-parse", "main") == current and git(bare, "rev-parse", "baseline") == initial
            and git(bare, "diff", "--name-only", "baseline", "main") == "boarding.py",
            "The bundle changed a different file or revision")


class Team(Series):
    roles = ROLES

    def create_next(self, cards, cycle):
        return create(self.node, cards, self.args, cycle)

    def reopen_report(self, state, report):
        if self.args.work:
            candidate = report["candidate"]
            require(state["gates"].get(candidate) == "adopted" and list(state["states"].values()) == ["completed"]
                    and state["view"]["spec"]["repos"][0]["revision"] == report["revision"],
                    "Restart lost the agreed revision")
            proof = assess(self.node, self.project, state["view"], candidate, self.members, adopted=True)
            require(proof == report["evidence_sha256"], "Restart lost the validation evidence")
            require(decision_receipt(state, candidate) == report["decision_sha256"],
                    "Restart lost or changed the linked decisions")
        else:
            require(report == {"original_reproduced":True} and not state["view"]["candidates"],
                    "The preflight changed the fixture")

    def state(self):
        require(not self.stop.is_set(), "Test stopped")
        state = self.node.rpc("status", project=self.project)
        self.check_projects(state)
        view = state["view"]
        require(view and view["spec"]["version"] == 1, "Initial exercise was not received")
        released = self.released_report if getattr(self, "released_project", None) == self.project else None
        verify_scope(state, self.node.fixture, self.owner, released=released)
        if hasattr(self, "members"):
            require(set(state["policy"]["grants"]) == set(self.members), "Membership changed")
        require(not any(t["question"] for t in view["tasks"].values()),
                "The trial needs human guidance")
        progress = (state["blocked"], [j["label"] for j in state["jobs"]],
                    list(state["states"].values()), list(state["gates"].values()))
        if progress != getattr(self, "last", None):
            output(phase="status", index=getattr(self, "index", None), progress=progress)
            self.last = progress
        return state

    def connect(self):
        self.run_id = self.project
        members = self.until("team roster", lambda s: participants(
            s, self.owner, self.project, self.args.work, schedule(self.args, self.cycle)))
        require(getattr(self, "members", members) == members, "The role assignment changed")
        self.members = members
        self.index = self.members.index(self.device)
        require(self.args.mode == "local" or ROLES[self.index] == self.args.role,
                "The proposed role does not match the local operator's selection")
        state = self.state()
        if self.args.work:
            require("decision_limits" in state, "The work trial needs a daemon with linked decisions")
        require(state["view"]["paused"] and not state["view"]["tasks"] and not state["bindings"]
                and not state["jobs"] and not state["contribution"]["enabled"],
                "Exercise began before all operators were ready")
        self.pair()

    def cli(self, *command, timeout=240):
        raw = subprocess.check_output(self.node.command + list(command), cwd=self.root,
                                      stdin=subprocess.DEVNULL, timeout=timeout)
        return json.loads(raw)

    def prepare(self):
        workers = WORKERS[self.index] if self.args.work else {}
        missing = set(workers).difference(self.state()["installed"])
        if missing:
            require(self.args.weights, "Missing "+", ".join(sorted(missing))+". Supply an offline --weights directory.")
            catalog = {item["name"]: item for item in self.cli("catalog")}
            for name in sorted(missing):
                entry = catalog[name]
                self.cli("provision","--model",name,"--quota-mib",str((entry["bytes"]+1048575)//1048576),
                         "--from-file",str(self.args.weights/entry["file"]))
        limits = self.state()
        options = limits["resource_limits"]
        options["guest"]["memory_mib"] = 512
        self.node.rpc("contribute", settings=limits["contribution"], limits=options,
                      expected=limits["limits_hash"])
        # Preflight uses no agents. The work trial lets only the first peer
        # validate. Each voter then has to rerun the check in a separate VM.
        cmd = ["enroll",self.project,"--spec",limits["spec_hash"],"--snapshot"]
        if not self.args.work or self.index == 1:
            cmd.append("--validate")
        if self.args.while_active and workers:
            cmd.append("--while-active")
        for name, roles in workers.items():
            cmd.extend(["--worker",name+"="+roles])
        self.cli(*cmd)
        current = self.state()
        require(current["example"] and current["replicated_input"]
                and {b["model"] for b in current["bindings"]} == set(workers),
                "Unexpected local scope or installed models")

    def baseline(self, passed):
        # A local-model idle label can hide a CPU cooldown on the guest.
        # Keep the quiet interval inside the existing phase deadline. A
        # baseline that actually starts is never retried by this exercise.
        quiet = None

        def ready(state):
            nonlocal quiet
            if (state["jobs"] or state["contribution"]["enabled"] is not True
                    or state["blocked"] not in (None, "Waiting for inactivity")
                    or state["automatic_guest_blocked"] == "Contributions paused"
                    or state["health"].get("memory_pressure") is not False
                    or state["health"].get("memory_retry_secs") != 0
                    or state["resource_limits"]["guest"]["memory_mib"] < 512
                    or baseline_hold(state) is not None):
                quiet = None
                return None
            now = time.monotonic()
            if quiet is None:
                quiet = now
            return True if now - quiet >= 15 else None

        self.until("safe VM capacity", ready)
        self.node.rpc("baseline", project=self.project)
        report = self.until("finished baseline", lambda s: s["baseline"] if not s["jobs"] else None)
        require(not report["failure"] and report["passed"] is passed and len(report["checks"]) == 1,
                "Unexpected VM baseline result")
        check = report["checks"][0]
        require(check["name"] == "boarding" and check["status"] == (0 if passed else 1)
                and ("OK" in check["output"] if passed else "AssertionError" in check["output"]),
                "Missing expected Python test output")
        output(phase="baseline", index=self.index, expected="passed" if passed else "failed",
               millis=check["millis"])

    def development(self):
        candidate = self.until("approved proposal and evidence", approved_proposal)
        state = self.state()
        proof = assess(self.node, self.project, state["view"], candidate, self.members)
        self.send("evidence", digest=proof)
        require(all(m["digest"] == proof for m in self.barrier("evidence").values()),
                "The three computers disagree on the candidate or proof objects")
        if self.index == 0:
            folder = self.root/f"result-{self.cycle}"
            folder.mkdir(mode=0o700)
            bundle = folder/"Valley Express.bundle"
            result = self.node.rpc("finish_example", project=self.project,
                                   candidate=candidate, output=str(bundle))
            initial = self.node.fixture["spec"]["repos"][0]["revision"]
            require(result["completed"], "Publisher did not finish the example")
            check_bundle(folder, bundle, result["commit"], initial)
        final = self.until("reconciled completion", lambda s: s if
            s["gates"].get(candidate) == "adopted" and list(s["states"].values()) == ["completed"]
            and decision_receipt(s, candidate) else None)
        revision = final["view"]["spec"]["repos"][0]["revision"]
        if self.index == 1:
            self.baseline(True)
        return dict(candidate=candidate, revision=revision, evidence_sha256=proof,
                    decision_sha256=decision_receipt(final, candidate))

    def run_cycle(self):
        self.connect()
        staged = self.args.work and self.args.mode == "local"
        # A single computer has one memory budget, but the three disposable
        # daemons have separate resource meters. Defer the reviewers locally.
        # On separate computers they can start at the same time.
        if not staged or self.index == 0:
            self.prepare()
        self.send("ready")
        self.barrier("ready")
        if self.index == 0:
            self.node.rpc("pause", project=self.project, paused=False)
        self.until("active project", lambda s: True if not s["view"]["paused"] else None)
        if self.args.work:
            if staged and self.index != 0:
                def preceding(s):
                    return True if any(self.index == 1 or c["reviews"]
                                       for c in s["view"]["candidates"].values()) else None
                self.until("preceding team member",preceding)
                self.prepare()
            report = self.development()
        else:
            # Run one VM at a time in the single-computer rehearsal.
            for i in range(3):
                if i == self.index:
                    self.baseline(False)
                self.send(f"baseline-{i}")
                self.barrier(f"baseline-{i}")
            report = dict(original_reproduced=True)
        self.node.rpc("stop_local")
        self.until("local stop", lambda s: True if not s["contribution"]["enabled"] and not s["jobs"] else None)
        return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode",choices=("local","owner","peer"))
    parser.add_argument("--loopback", action="store_true",
                        help="Restrict separate owner and peer terminals to this computer")
    parser.add_argument("--binary",required=True,type=Path,help="Packaged kithraild with matching tools")
    parser.add_argument("--owner-id",help="Verified temporary owner fingerprint for peer mode")
    parser.add_argument("--role",choices=ROLES[1:],help="Locally authorized peer role")
    parser.add_argument("--work",action="store_true",help="Use the local models for the coding exercise")
    parser.add_argument("--weights",type=Path,help="Directory of approved GGUF files for missing local roles")
    parser.add_argument("--while-active",action="store_true",help="Permit local test inference during computer use")
    parser.add_argument("--deadline",type=int,default=2400,help="Maximum seconds per phase")
    arguments(parser)
    args = parser.parse_args()
    if not valid(args):
        parser.error("Check --cycles, --interval, --restart-every and --max-mib")
    if args.mode == "peer":
        if not args.role or not re.fullmatch("[a-f0-9]{64}",args.owner_id or ""):
            parser.error("Specify --owner-id and --role on a peer")
    else:
        if args.role or args.owner_id:
            parser.error("Only a peer selects a role or supplies an owner fingerprint")
        args.role = "author"
    if not args.work and (args.weights or args.while_active):
        parser.error("--weights and --while-active require --work")
    if not 30 <= args.deadline <= 14400:
        parser.error("Use a phase deadline between 30 seconds and four hours")
    args.size = 3
    args.binary = args.binary.resolve(strict=True)
    if args.weights:
        args.weights = args.weights.resolve(strict=True)
    stop = threading.Event()
    def cancel(*_):
        stop.set()
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, cancel)
    signal.signal(signal.SIGINT, cancel)
    os.umask(0o077)
    if args.mode == "local":
        rehearse(args,stop,prepare=temporary,create_project=create,trial=Team)
    else:
        if args.mode == "owner":
            print("Peer 1 validates and reviews. Peer 2 independently reviews.",flush=True)
        with temporary(args) as node:
            project = enroll(node,args,create)
            Team(node,project,args.owner_id or node.device["id"],args,stop).exercise()


if __name__ == "__main__":
    main()
