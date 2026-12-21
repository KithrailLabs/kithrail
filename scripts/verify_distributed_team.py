#!/usr/bin/env python3
"""Real offline models working across three local daemon processes over iroh.

Only a disposable repository is committed. The two reviewer profiles receive
encrypted snapshots, never a checkout path or external accounts. Each agent
uses its own registered model. The publisher goes offline before approvals.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import time

from soak import Node, converge
from verify_local_team import code_fixture, git, stage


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


def wait_for(nodes, project, deadline, predicate, description):
    previous = None
    while time.monotonic() < deadline:
        snapshots = [state(n, project) for n in nodes]
        summary = [(len(s["view"]["agents"]), list(s["states"].values()),
                    [j["label"] for j in s["jobs"]], list(s["gates"].values()),
                    [len(c["reviews"]) for c in s["view"]["candidates"].values()])
                   for s in snapshots]
        if previous != summary:
            print(description, summary, flush=True)
            previous = summary
        for snapshot in snapshots:
            for cid,queue in snapshot["review_queue"].items():
                c=snapshot["view"]["candidates"][cid]
                if queue["remaining"]!=2-len(c["reviews"]) or any(
                      r["agent"] in c["authors"] or r["agent"] in c["reviews"] for r in queue["local"]):
                    raise RuntimeError("Reviewer availability or independence mismatch")
        result = predicate(snapshots)
        if result:
            return result
        time.sleep(0.6)
    raise RuntimeError(f"Timed out during {description}. Activity on each peer: "
                       + str([s["activity"][:3] for s in snapshots]))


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


def check_evidence(node, project, candidate, reviewers):
    view = state(node, project)["view"]
    change = view["candidates"][candidate]
    expected = {r.device["id"] for r in reviewers}
    if change["published"] or change["adopted"] or change["validator"] not in expected:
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
    binary = stage(args, root) / "kithraild"
    for name in ["owner", "examiner", "inspector"]:
        nodes.append(Node(root, binary, name, mode="local"))
    owner, *reviewers = nodes
    spec = dict(version=1, name="Railways", vision="A railway across a small valley.",
                allowed_providers=["local"])
    repo, files, title = code_fixture(root, spec, multi=True)
    (repo / "unselected.txt").write_text("Keep outside approved project inputs\n")
    project = owner.rpc("create", spec=spec)["project"]
    owner.rpc("pause", project=project, paused=True)
    hidden = owner.rpc("create", spec=dict(version=1, name="Private notes", vision="Unrelated"))["project"]
    for other in reviewers:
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
    for peer in reviewers:
        if hidden in [p["id"] for p in state(peer, project)["projects"]]:
            raise RuntimeError("Unauthorized project disclosed")
    roles = [
        {"qwen3-0.6b-q8": ["classify"], "qwen2.5-coder-1.5b-q4": ["implement"]},
        {"qwen3-1.7b-q8": ["review", "assist"]},
        {"qwen3-4b-q4": ["review"]},
    ]
    deadline = time.monotonic() + args.timeout
    for i, (node, models) in enumerate(zip(nodes, roles)):
        scope=json.loads(subprocess.check_output(node.command+["scope",project]))
        enroll=node.command+["enroll",project,"--spec",scope["spec_hash"]]
        if args.while_active:
            enroll.append("--while-active")
        enroll.extend(["--snapshot"] if i else ["--checkout","demo="+str(repo)])
        if i==1:
            enroll.append("--validate")
        for model,skills in models.items():
            enroll.extend(["--worker",model+"="+",".join(skills)])
        subprocess.run(enroll,check=True,stdout=subprocess.DEVNULL,timeout=90)
        if i == 0:
            subprocess.run(node.command+["share",project],check=True,stdout=subprocess.DEVNULL)
            for reviewer in reviewers:
                reviewer.rpc("pair", ticket=node.rpc("ticket", project=project))
            wait_for(reviewers, project, deadline, lambda ss: all(
                s["view"]["snapshot"] for s in ss), "sharing")
        else:
            assignment = node.rpc("settings")["projects"][project]
            if assignment["roots"] or not assignment["replicated_input"]:
                raise RuntimeError("Reviewer has local checkout access")
    owner.rpc("objective", project=project, title=title)
    owner.rpc("pause", project=project, paused=False)
    wait_for(reviewers, project, deadline, lambda ss: all(
        "review" in s["gates"].values() for s in ss), "authoring and independent validation")
    owner.stop()
    print("Publisher offline while the other two peers review", flush=True)
    candidate = wait_for(reviewers, project, deadline, approved, "peer review")
    if any(state(r, project)["view"]["candidates"][candidate]["published"] for r in reviewers):
        raise RuntimeError("Unauthorized integration")
    owner.start()
    if wait_for(nodes, project, deadline, approved, "recovering publisher") != candidate:
        raise RuntimeError("Selection changed during reconciliation")
    change = check_evidence(owner, project, candidate, reviewers)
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
    # A baseline on the reviewer has to replay the receipt from the old snapshot.
    reviewers[0].rpc("baseline", project=project)
    wait_for([reviewers[0]], project, deadline,
             lambda ss: ss[0]["baseline"] and ss[0]["baseline"]["passed"], "post-merge baseline")
    print(json.dumps(dict(nodes=len(nodes), agents=4, independent_reviews=len(change["reviews"]),
                          approved_files=len(files), candidate=candidate, revision=head,
                          baseline=True, published=False, external_accounts=0)), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ["daemon", "vm", "worker", "image", "weights"]:
        parser.add_argument("--" + arg, type=Path, required=True)
    from verify_install import add_activity_option
    add_activity_option(parser)
    parser.add_argument("--timeout", type=int, help="Overall work deadline, including idle time")
    args = parser.parse_args()
    if args.timeout is None:
        args.timeout = 900 if args.while_active else 1500
    nodes = []
    with tempfile.TemporaryDirectory(prefix="kr-team-") as work:
        try:
            run(args, Path(work).resolve(), nodes)
        finally:
            for node in nodes:
                node.stop()


if __name__ == "__main__":
    main()
