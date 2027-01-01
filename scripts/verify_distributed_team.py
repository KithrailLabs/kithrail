#!/usr/bin/env python3
"""Real offline models working across three or four local daemons over iroh.

Only a disposable repository is committed. The two reviewer profiles receive
encrypted snapshots, never a checkout path or external accounts. Each agent
uses its own registered model. The owner goes offline before approvals.
The optional four-process run assigns validation to its own model-free node.
Operator groups are simulated here. All processes run on the same machine.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from soak import Node, converge, private_home
from verify_install import add_activity_option, verify_limits
from trial_repository import code_fixture, git, stage


def state(node, project):
    snapshot = node.rpc("status", project=project)
    if not snapshot.get("network") or not snapshot.get("loopback_only"):
        raise RuntimeError("A local rehearsal requires a loopback-only peer")
    view = snapshot["view"]
    if snapshot["accounts"] or any(b["provider"] != "local" for b in snapshot["bindings"]):
        raise RuntimeError("External account configured in a local test")
    if view["spec"]["publish"] or view["spec"]["allowed_providers"] != ["local"]:
        raise RuntimeError("Unsafe project scope")
    if any(t["question"] for t in view["tasks"].values()):
        raise RuntimeError("Human intervention requested")
    return snapshot


# Status contains private project text, identifiers and free-form explanations.
# Only these categories and aggregate measurements belong in a shareable trace.
STAGES = {"sharing", "authoring and independent validation", "peer review",
          "recovering publisher", "synchronizing evidence", "integration",
          "post-merge baseline", "Registering identities"}
STATES = {"proposed", "ready", "claimed", "running", "validation", "review", "integration",
          "completed", "blocked", "suspended", "rejected", "superseded", "reopened", "cancelled"}
GATES = {"stale", "tests", "failed", "review", "visual", "rejected", "permission",
         "approved", "published", "adopted"}
OPERATIONS = {"baseline", "benchmark", "benchmark_edits", "connect", "plan", "implement",
              "validate", "reproduce", "review", "publish", "assist", "discover"}
PHASES = {"Preparing local model": "preparing", "Waiting for provider": "waiting",
          "Loading weights": "loading", "Reading prompt": "reading", "Generating": "generating"}
REASONS = {
    "Contributions paused": "paused", "Project paused": "paused",
    "Waiting for a fresh system reading": "sampling", "Outside contribution hours": "schedule",
    "Waiting for a power reading": "power_unknown", "AC power required": "battery",
    "Thermal pressure": "thermal", "Waiting for a fresh temperature reading": "thermal_pending",
    "Memory pressure": "memory", "Waiting for memory to settle": "memory_recovery",
    "Waiting for inactivity": "idle", "CPU limit": "cpu", "GPU limit": "gpu",
    "Waiting for GPU readings from all adapters": "gpu_pending",
    "Waiting for CPU load to settle": "cpu_recovery", "Waiting for GPU load to settle": "gpu_recovery",
    "Reviewing in a private guest": "reviewing", "Waiting for synchronization": "sync",
    "Compatible environment required": "environment", "Waiting for encrypted inputs and evidence": "inputs",
    "Waiting for model memory": "model_memory", "Temporary retry delay": "retry",
    "Insufficient authorized allowance": "allowance", "Required reviews already in progress": "in_progress",
    "Worker busy": "worker_busy", "Provider at its agent limit": "provider_busy",
    "All work slots on this computer are in use": "slots", "Queued for review": "queued",
}


def categories(values, allowed):
    def category(value):
        if isinstance(value, str):
            if value in allowed:
                return allowed[value] if isinstance(allowed, dict) else value
            # reservations::shortfall inserts measured amounts in the reason.
            if allowed is REASONS:
                match = re.fullmatch(r"Needs [0-9]{1,20} MiB of (memory|disk space), "
                                     r"[0-9]{1,20} MiB available after reserves", value)
                if match:
                    return "memory_reserved" if match[1] == "memory" else "disk_reserved"
        return "other"

    counts = Counter(category(v) for v in values if v is not None)
    return ",".join(f"{key}({counts[key]})" for key in sorted(counts)) or "-"


def unsigned(value, maximum=2**64 - 1):
    return type(value) is int and 0 <= value <= maximum


def peer_progress(s):
    """Return state transitions and volatile measurements separately."""
    jobs, bindings = s["jobs"], s["bindings"]
    queues = list(s["review_queue"].values())
    local = [r for q in queues for r in q["local"]]
    candidates = s["view"]["candidates"].values()
    progress = [j["progress"] for j in jobs if isinstance(j.get("progress"), dict)]
    kinds = [j["operation"].get("kind") if isinstance(j.get("operation"), dict) else "other"
             for j in jobs]
    signals = [s.get("blocked"), s.get("automatic_guest_blocked")]
    signals.extend(b.get("accelerator_hold") for b in bindings)
    health = s.get("health", {})
    pressure = [k for k in ("memory_pressure", "hot", "thermal_pending") if health.get(k) is True]
    now = s.get("time")
    retries = [r["retry_at"] - now for r in bindings + local
               if unsigned(now) and unsigned(r.get("retry_at")) and r["retry_at"] > now]

    # Device-local totals already include earlier calls. Never add successive
    # samples or infer an interruption merely because a job disappeared.
    def interruptions(activity):
        return sum(u["interruptions"] for u in s.get("model_usage", [])
                   if u.get("activity") == activity and unsigned(u.get("interruptions")))

    def reviews(field):
        return sum(q[field] for q in queues if unsigned(q.get(field)))

    state = (
        f"agents={len(s['view']['agents'])} "
        f"registered={sum(b.get('registered') is True for b in bindings)}/{len(bindings)} "
        f"states={categories(s['states'].values(), STATES)} gates={categories(s['gates'].values(), GATES)} "
        f"jobs={categories(kinds, OPERATIONS)} phases={categories((p.get('phase') for p in progress), PHASES)} "
        f"votes={sum(len(c['reviews']) for c in candidates)} remaining={reviews('remaining')} "
        f"eligible={reviews('eligible')} remote_online={reviews('remote_online')} "
        f"pending_evidence={len(s.get('pending_evidence', {}))} "
        f"review_interruptions={interruptions('Reviewing')} connect_interruptions={interruptions('Connecting')} "
        f"pressure={','.join(pressure) or '-'} blocked={categories(signals, REASONS)} "
        f"reviewers={categories((r.get('reason') for r in local), REASONS)} "
        f"holds={sum(r.get('hold') is not None for r in local)} "
        f"retests={sum(r.get('review_test_needed') is True for r in local)} retries={len(retries)}"
    )
    readings = [f"{key}={health[key]}" for key, limit in (
        ("cpu_pct", 100), ("gpu_pct", 100), ("free_mib", 2**32 - 1), ("memory_retry_secs", 65535))
        if unsigned(health.get(key), limit)]
    if retries:
        readings.append(f"next_retry_s={min(retries)}")
    if progress:
        size = sum(p["response_bytes"] for p in progress if unsigned(p.get("response_bytes")))
        readings.append(f"response_bytes={size}")
    return state, " ".join(readings)


def wait_for(nodes, project, deadline, predicate, description):
    stage = description if isinstance(description, str) and description in STAGES else "team stage"
    started = last_report = time.monotonic()
    previous = None
    polls = changes = 0
    peers = []

    def report(at):
        details = " ".join(f"p{i}[{fixed} {live}]" for i, (fixed, live) in enumerate(peers))
        return f"{stage} elapsed_s={int(at - started)} polls={polls} changes={changes} {details}".rstrip()

    while time.monotonic() < deadline:
        snapshots = [state(n, project) for n in nodes]
        for snapshot in snapshots:
            for cid, queue in snapshot["review_queue"].items():
                c = snapshot["view"]["candidates"][cid]
                if queue["remaining"] != 2 - len(c["reviews"]) or any(
                        r["agent"] in c["authors"] or r["agent"] in c["reviews"] for r in queue["local"]):
                    raise RuntimeError("Reviewer availability or independence mismatch")
        peers = [peer_progress(s) for s in snapshots]
        summary = [fixed for fixed, _ in peers]
        now = time.monotonic()
        polls += 1
        if summary != previous or now - last_report >= 30:
            if previous is not None and summary != previous:
                changes += 1
            # Keep diagnostics distinct from the final machine-readable row.
            print("Team progress", report(now), flush=True)
            previous, last_report = summary, now
        result = predicate(snapshots)
        if result:
            return result
        time.sleep(0.6)
    raise RuntimeError("Timed out during " + report(time.monotonic()))


def approved(snapshots):
    available = [{cid for cid, gate in s["gates"].items() if gate == "approved"} for s in snapshots]
    same = set.intersection(*available)
    if not same:
        return None
    if len(same) != 1:
        raise RuntimeError("Several approved candidates for a single task")
    candidate = same.pop()
    results = [s["view"]["candidates"][candidate] for s in snapshots]
    if any(c != results[0] for c in results):
        return None
    return candidate


def check_groups(roster, ids):
    if not isinstance(roster, dict) or len(ids) != 4 or roster.get("excluded") != []:
        raise RuntimeError("Expected a complete, unexcluded four-operator roster")
    operators = roster.get("operators")
    if not isinstance(operators, dict) or set(operators) != ids or len(set(operators.values())) != 4:
        raise RuntimeError("Each role requires a separate operator group")


def separate_groups(nodes, project):
    owner = nodes[0]
    ids = {n.device["id"] for n in nodes}
    options = dict(project=project, proposal=dict(mode="independent",
                   groups=[[n.device["id"]] for n in nodes], exclude=[]))
    preview = owner.rpc("review_groups", **options)
    if not preview["ready"] or preview["eligible_operators"] != 4:
        raise RuntimeError("Review roster not ready")
    check_groups(preview["proposed"], ids)
    result = owner.rpc("review_groups", **options, confirm=preview["approval"])
    if result["current"] != preview["proposed"] or result["epoch"] != preview["epoch"] + 1:
        raise RuntimeError("Signed roster differed from the approved operator groups")
    for peer in nodes[1:]:
        peer.rpc("pair", ticket=owner.rpc("ticket", project=project))
    converge(nodes, project, 0)
    verify_groups(nodes, project, result["current"])
    return result["current"]


def verify_groups(nodes, project, roster):
    check_groups(roster, {n.device["id"] for n in nodes})
    for node in nodes:
        status = state(node, project)
        policy = status["policy"]
        if (policy.get("public_reviews") != roster or policy["allow_publish"]
                or status.get("rewards") != {"state": "disabled"}):
            raise RuntimeError("Operator, publication or reward policy changed")


def contribution(node, *command):
    result = json.loads(subprocess.check_output(
        node.command + ["contribution", *command], stdin=subprocess.DEVNULL, timeout=30))
    if result["payment_authorized"] is not False:
        raise RuntimeError("Unexpected payment authority")
    return result


def private_record(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_mode & 0o077:
        raise RuntimeError("A private observation was not saved securely")
    return json.loads(path.read_bytes())["value"]


def check_observation(value, brief, observer, statement, challenge, delivery, validator, reviewers):
    result = value["result"]
    if (value["observer"] != observer or value["version"] != 1 or value["brief"] != brief
            or result["challenge"] != challenge or len(result["tasks"]) != 1 or result["findings"]):
        raise RuntimeError("Wrong observer, scope, challenge or outcome")
    task = result["tasks"][0]
    if (task["status"] != delivery or task["authors"] != [brief["owner"]]
            or task["verifier"] != validator or len(task["reviews"]) != 2
            or {r["device"] for r in task["reviews"] if r["approved"] is True} != reviewers
            or any(task[k] != statement[k] for k in ("work", "proposal", "evidence"))):
        raise RuntimeError("A role, outcome or evidence commitment changed")


def attest_stage(root, nodes, project, objective, candidate, brief, gate, deadline):
    """Sign each projection locally. Keep all operator and proof data in the scratch profile."""
    wait_for(nodes, project, deadline, lambda ss: all(
        s["gates"].get(candidate) == gate and candidate not in s["pending_evidence"]
        for s in ss), "synchronizing evidence")
    owner = nodes[0]
    path = root / (gate + ".json")
    exported = contribution(owner, "export", project, candidate, "--output", path)
    if (exported["issuer"] != owner.device["id"] or exported["gate_at_issue"] != gate
            or not exported["current_at_issue"] or exported["scope"] != brief["scope"]):
        raise RuntimeError("Unexpected statement issuer, stage or scope")
    statement = private_record(path)
    verify = ["--issuer", owner.device["id"], "--scope", brief["scope"],
              "--project", project, "--candidate", candidate]
    delivery = {"approved":"verified_proposal", "adopted":"integrated"}[gate]
    reviewers = {n.device["id"] for n in nodes[1:3]}
    challenge = secrets.token_hex(32)
    agreed = set()
    for i, node in enumerate(nodes):
        compared = contribution(node, "verify", path, *verify)
        if compared != exported or not compared["checked_local_projection"]:
            raise RuntimeError("Independent projection mismatch")
        output = root / (gate + "-observer-" + str(i) + ".json")
        report = contribution(node, "attest", project, objective,
                              "--challenge", challenge, "--output", output)
        check_observation(private_record(output), brief, node.device["id"], statement, challenge,
                          delivery, nodes[3].device["id"], reviewers)
        agreed.add(report["result"])
    if len(agreed) != 1 or None in agreed:
        raise RuntimeError("Signed observations disagree")
    if gate == "adopted":
        stale = subprocess.run(nodes[3].command + ["contribution", "verify", root/"approved.json", *verify],
                               capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
        if stale.returncode <= 0 or b"historical or different" not in stale.stderr:
            raise RuntimeError("A previous approval was not rejected as stale")
    return len(nodes)


def check_evidence(node, project, candidate, reviewers, validator):
    view = state(node, project)["view"]
    change = view["candidates"][candidate]
    expected = {r.device["id"] for r in reviewers}
    if change["published"] or change["adopted"] or change["validator"] != validator.device["id"]:
        raise RuntimeError("Unexpected integration or validator")
    agents = view["agents"]
    if {agents[a]["node"] for a in change["authors"]} != {node.device["id"]}:
        raise RuntimeError("Author does not belong to the owner node")
    votes = change["reviews"]
    if len(votes) != 2 or {agents[a]["node"] for a in votes} != expected or set(votes).intersection(change["authors"]):
        raise RuntimeError("Review identities are not independent")
    seen = set()
    if len(change["checks"]) != 1 or not change["checks"][0]["passed"]:
        raise RuntimeError("Missing passing validation")
    for actor, proof in [(None, change["checks"][0]["proof"])] + [
        (reviewer, vote["reruns"][0]["proof"]) for reviewer, vote in votes.items()
    ]:
        evidence = node.rpc("evidence", project=project, object=proof)
        if proof in seen or evidence["artifact"] != change["artifact"] or evidence["status"] != 0:
            raise RuntimeError("Reused, failing or unrelated evidence")
        if actor is not None and (
            evidence["reviewer"] != actor or not votes[actor]["approve"]
            or votes[actor]["blocking"] or not votes[actor]["evidence"].strip()
        ):
            raise RuntimeError("Invalid independent review")
        seen.add(proof)
    if len(seen) != 3:
        raise RuntimeError("Expected three independent guest executions")
    return change


def run(args, root, nodes):
    started = time.monotonic()
    observations = 0
    binary = args.binary.resolve(strict=True) if args.binary else stage(args, root) / "kithraild"
    names = ["owner", "examiner", "inspector"]
    if args.separate_operators:
        names.append("validator")
    for name in names:
        node = Node(root, binary, name, mode="local")
        nodes.append(node)
        if args.separate_operators:
            if node.rpc("rewards", request={"action":"disable"}) != {"state":"disabled"}:
                raise RuntimeError("Could not opt out of rewards")
    owner, *peers = nodes
    reviewers = peers[:2]
    validator = peers[2] if args.separate_operators else reviewers[0]
    spec = dict(version=1, name="Railways", vision="A railway across a small valley.",
                allowed_providers=["local"])
    repo, files, title = code_fixture(root, spec, multi=True)
    (repo / "unselected.txt").write_text("Keep outside approved project inputs\n")
    project = owner.rpc("create", spec=spec)["project"]
    owner.rpc("pause", project=project, paused=True)
    hidden = owner.rpc("create", spec=dict(version=1, name="Private notes", vision="Unrelated"))["project"]
    for other in peers:
        invitation = subprocess.check_output(owner.command + [
            "invite",project,"--recipient",other.device["id"],"--role","executor",
            "--trusted","--days","1","--hours","1"],input=json.dumps(other.device),text=True)
        subprocess.run(other.command+["join","--owner",owner.device["id"]],input=invitation,
                       text=True,check=True,stdout=subprocess.DEVNULL)
    for node in nodes:
        for other in nodes:
            if node is not other:
                node.rpc("pair", ticket=other.rpc("ticket", project=project))
    converge(nodes, project, 0)
    roster = separate_groups(nodes, project) if args.separate_operators else None
    for peer in peers:
        if hidden in [p["id"] for p in state(peer, project)["projects"]]:
            raise RuntimeError("Unauthorized project disclosed")
    roles = [
        {"qwen3-0.6b-q8": ["classify"], "qwen2.5-coder-1.5b-q4": ["implement"]},
        {"qwen3-1.7b-q8": ["review", "assist"]},
        {"qwen3-4b-q4": ["review"]},
    ]
    if roster:
        roles.append({})
    deadline = time.monotonic() + args.timeout
    for i, (node, models) in enumerate(zip(nodes, roles, strict=True)):
        before = state(node, project)["contribution"]
        scope=json.loads(subprocess.check_output(node.command+["scope",project]))
        enroll=node.command+["enroll",project,"--spec",scope["spec_hash"]]
        if args.while_active:
            enroll.append("--while-active")
        enroll.extend(["--snapshot"] if i else ["--checkout","demo="+str(repo)])
        if node is validator:
            enroll.append("--validate")
        for model,skills in models.items():
            enroll.extend(["--worker",model+"="+",".join(skills)])
        subprocess.run(enroll,check=True,stdout=subprocess.DEVNULL,timeout=90)
        active = state(node, project)
        verify_limits(before, active["contribution"], args.while_active)
        if {b["model"] for b in active["bindings"]} != set(models):
            raise RuntimeError("Unexpected worker on this node")
        if i == 0:
            subprocess.run(node.command+["share",project],check=True,stdout=subprocess.DEVNULL)
            for peer in peers:
                peer.rpc("pair", ticket=node.rpc("ticket", project=project))
            wait_for(peers, project, deadline, lambda ss: all(
                s["view"]["snapshot"] for s in ss), "sharing")
        else:
            assignment = node.rpc("settings")["projects"][project]
            if (assignment["roots"] or not assignment["replicated_input"]
                    or assignment["validation"] != (node is validator)):
                raise RuntimeError("Peer checkout or validation permissions changed")
    objective = owner.rpc("objective", project=project, title=title)["objective"]
    if roster:
        path = root / "brief.json"
        contribution(owner, "brief", project, objective, "--output", path)
        brief = private_record(path)["brief"]
        if brief["operators"] != roster["operators"] or brief["owner"] != owner.device["id"]:
            raise RuntimeError("Original brief omitted an operator or changed the owner")
    owner.rpc("pause", project=project, paused=False)
    wait_for(peers, project, deadline, lambda ss: all(
        "review" in s["gates"].values() for s in ss), "authoring and independent validation")
    owner.stop()
    offline = time.monotonic()
    if roster and any(c["reviews"] for n in peers for c in state(n, project)["view"]["candidates"].values()):
        raise RuntimeError("Review began before the owner outage was confirmed")
    print("Publisher offline while the other two peers review", flush=True)
    candidate = wait_for(peers, project, deadline, approved, "peer review")
    if any(state(r, project)["view"]["candidates"][candidate]["published"] for r in peers):
        raise RuntimeError("Unauthorized integration")
    outage = time.monotonic() - offline
    owner.start()
    if wait_for(nodes, project, deadline, approved, "recovering publisher") != candidate:
        raise RuntimeError("Selection changed during reconciliation")
    if roster:
        verify_groups(nodes, project, roster)
        observations += attest_stage(root, nodes, project, objective, candidate, brief, "approved", deadline)
    change = check_evidence(owner, project, candidate, reviewers, validator)
    if git(repo, "rev-parse", "HEAD") != spec["repos"][0]["revision"] or git(repo, "diff", "--name-only"):
        raise RuntimeError("Host checkout modified by the daemon")
    patch = root / "reviewed.patch"
    subprocess.run(owner.command + ["patch", project, candidate, "demo", patch], check=True)
    git(repo, "apply", "--check", str(patch))
    git(repo, "apply", str(patch))
    if ((repo / "route.sh").read_text().strip() != "echo downtown"
            or (repo / "sign.txt").read_text().strip() != "downtown"
            or set(git(repo, "diff", "--name-only").splitlines()) != set(files)):
        raise RuntimeError("Exported change does not match the request")
    git(repo, "add", *files)
    git(repo, "commit", "-qm", "Accept the verified fixture change")
    expected = owner.rpc("adoption", project=project, candidate=candidate)["commits"]
    owner.rpc("adoption", project=project, candidate=candidate, expected=expected)
    head = git(repo, "rev-parse", "HEAD")
    wait_for(nodes, project, deadline, lambda ss: all(
        s["gates"].get(candidate) == "adopted" and s["states"][change["task"]] == "completed"
        and s["view"]["spec"]["repos"][0]["revision"] == head for s in ss), "integration")
    # Validation must replay the receipt from the old snapshot after adoption.
    validator.rpc("baseline", project=project)
    wait_for([validator], project, deadline,
             lambda ss: ss[0]["baseline"] and ss[0]["baseline"]["passed"], "post-merge baseline")
    if roster:
        verify_groups(nodes, project, roster)
        observations += attest_stage(root, nodes, project, objective, candidate, brief, "adopted", deadline)
    agents = len(state(owner, project)["view"]["agents"])
    if agents != sum(len(models) for models in roles):
        raise RuntimeError("Persistent agent roster changed")
    print(json.dumps(dict(nodes=len(nodes), agents=agents, independent_reviews=len(change["reviews"]),
                          approved_files=len(files), candidate=candidate, revision=head,
                          simulated_operator_groups=4 if roster else 0,
                          signed_observations=observations, stale_checked=bool(roster),
                          owner_offline_seconds=round(outage, 3), seconds=round(time.monotonic()-started, 3),
                          baseline=True, published=False, external_accounts=0)), flush=True)


def options(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path,
                        help="Use the kithraild, helpers and four CPU models of an independently verified installation")
    staged = ("daemon", "vm", "worker", "image", "weights")
    for arg in staged:
        parser.add_argument("--" + arg, type=Path)
    add_activity_option(parser)
    parser.add_argument("--separate-operators", action="store_true",
                        help="Exercise a fourth, model-free validator and four simulated operator groups")
    parser.add_argument("--timeout", type=int, help="Overall work deadline, including idle time")
    args = parser.parse_args(argv)
    paths = [getattr(args, k) for k in staged]
    if args.binary and any(paths):
        parser.error("Choose an installation or a separately staged test team")
    if not args.binary and not all(paths):
        parser.error("Provide --binary or all five of --daemon --vm --worker --image --weights")
    if args.timeout is None:
        args.timeout = 900 if args.while_active else 1500
    if args.timeout <= 0:
        parser.error("Supply a positive timeout in seconds")
    return args


def main():
    args = options()
    nodes = []
    with tempfile.TemporaryDirectory(prefix="kr-team-") as work, private_home(work) as root:
        try:
            run(args, root, nodes)
        finally:
            for node in nodes:
                node.stop()


if __name__ == "__main__":
    main()
