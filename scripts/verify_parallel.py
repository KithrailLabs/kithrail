#!/usr/bin/env python3
"""Run a broad document objective on three isolated local peers.

Two writers share no model process. A trusted third computer runs distinct
reviewers, using new guests for the two independent assessments. The owner integrates
reviewed documents automatically. No Git account or provider login is used.
"""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
from soak import Node, converge, private_home
from trial_repository import stage
from verify_distributed_team import state,wait_for
from verify_install import verify_reward_choice, verify_wallet_free

OBJECTIVE = """Write a short station notice for the Sunrise express train from Alder station to Birch station.
Write a short station notice for the Moonrise express train from Birch station to Cedar station.
Then write a combined passenger guide naming both trains and all three stations from the two approved notices."""

BROAD = ("Prepare passenger notices about two express services in the valley. The Sunrise train from Alder to Birch and "
         "the Moonrise train from Birch to Cedar are independent sections. Write a short notice for each service. "
         "A final through journey guide must use both notices and name both trains and all three stations, in order. "
         "Keep it brief. Do not invent times, fares, or platform numbers.")


def local_writes(snapshot, device):
    """Bind each local job to the matching signed, running attempt."""
    active = set()
    view = snapshot["view"]
    for job in snapshot["jobs"]:
        operation = job["operation"]
        task = job["task"]
        if operation["kind"] != "implement" or snapshot["states"].get(task) != "running":
            continue
        attempt = operation["attempt"]
        row = view["attempts"].get(attempt)
        if (snapshot["active_attempts"].get(task) == attempt and row
                and row["task"] == task and row["agent"] == job["agent"]
                and row["started"] and not row["suspended"] and not row["result"]
                and view["agents"][row["agent"]]["node"] == device):
            active.add((task, attempt))
    return active


def concurrent_writes(owner, writer, first, second, read_owner):
    """Observe the same owner attempt on both sides of a different peer's job."""
    if owner == writer:
        raise RuntimeError("Expected distinct writer devices")
    left = local_writes(first, owner)
    right = local_writes(second, writer)
    if left and right:
        stable = left & local_writes(read_owner(), owner)
        for primary in sorted(stable):
            for peer in sorted(right):
                if primary[0] != peer[0]:
                    return primary, peer
    return None


def verify_reviewed_sections(node, project, candidates, first, second):
    """Include earlier drafts even when a later correction was accepted."""
    other = {first: ("moonrise", "cedar"), second: ("sunrise", "alder")}
    for candidate in candidates:
        excluded = other.get(candidate["task"])
        if not excluded or not candidate["reviews"]:
            continue
        text = node.rpc("evidence", project=project, object=candidate["artifact"])["summary"]
        if any(word in text.casefold() for word in excluded):
            raise RuntimeError("Independent notices were mixed before review")


def verify_votes(task, result, agents, validator):
    """Apply the signed task risk to the three available review seats."""
    risk = task["work"]["risk"]
    votes = result["reviews"]
    yes = [vote for vote in votes.values() if vote["approve"]]
    if (not result["published"] or result["risk"] != risk or
            result["task"] != task["id"] or result["validator"] != validator):
        raise RuntimeError("Wrong task, risk, publication or validator")
    for who, vote in votes.items():
        if (vote["blocking"] or who in result["authors"] or who != vote["reviewer"]
                or vote["family"] != agents[who]["family"]
                or vote["weight"] != result["weights"].get(who, 1000)):
            raise RuntimeError("Review integrity failure")
    if risk == "routine":
        if len(votes) not in (2, 3) or len(yes) != 2:
            raise RuntimeError("Routine document requires two approvals")
        if 3 * sum(v["weight"] for v in yes) < 2 * sum(v["weight"] for v in votes.values()):
            raise RuntimeError("Insufficient weighted vote")
    elif risk == "high":
        if (len(votes) != 3 or len(yes) != 3 or len({v["family"] for v in yes}) < 2
                or any(agents[a]["node"] == validator for a in result["authors"])):
            raise RuntimeError("High-risk work needs independent validation and three unanimous reviewers across families")
    else:
        raise RuntimeError("The rehearsal grants no reserved authority")
    return len(yes)


def run(args,root,stack):
    binary=stage(args,root)/"kithraild"
    nodes=[]
    for name in ["owner","writer","reviews"]:
        node=Node(root,binary,name,mode="local")
        stack.callback(node.stop)
        if args.decline_rewards:
            verify_reward_choice(node.rpc("status"), node.rpc, decline_only=True)
        nodes.append(node)
    owner=nodes[0]
    project=owner.rpc("create",spec={"version":1,"name":"Valley express","vision":"Write clear, accurate passenger information for a railway.","allowed_providers":["local"]})["project"]
    owner.rpc("pause",project=project,paused=True)
    for node in nodes[1:]:
        invitation=owner.rpc("invite",project=project,ttl=3600,grant=dict(
            device=node.device,role="executor",trusted=True,expires=0))
        node.rpc("join",**invitation)
    for node in nodes:
        for other in nodes:
            if node is not other:
                node.rpc("pair",ticket=other.rpc("ticket",project=project))
    converge(nodes,project,0)
    roles=[["qwen3-0.6b-q8=classify,draft"],["qwen3-0.6b-q8=draft"],
           ["qwen2.5-coder-1.5b-q4=review","qwen3-1.7b-q8=review,assist","qwen3-4b-q4=review"]]
    if args.broad:
        roles[0]=["qwen3-0.6b-q8=draft"]
        roles[2][-1]="qwen3-4b-q4=plan,review"
    for node,members in zip(nodes,roles):
        current=state(node,project)
        enroll=node.command+["enroll",project,"--spec",current["spec_hash"]]
        if args.while_active:
            enroll.append("--while-active")
        if node is nodes[2]:enroll.append("--validate")
        for item in members:enroll.extend(["--worker",item])
        subprocess.run(enroll,check=True,stdout=subprocess.DEVNULL,timeout=90)
    owner.rpc("pause",project=project,paused=False)
    wait_for(nodes,project,time.monotonic()+args.timeout,
             lambda snapshots: all(len(s["view"]["agents"])==5 and not s["jobs"] for s in snapshots),
             "Registering identities")
    owner.rpc("objective",project=project,title=BROAD if args.broad else OBJECTIVE)
    start=time.monotonic()
    overlap=None
    stopped=None
    previous=None
    seen=set()
    while time.monotonic()-start<args.timeout:
        snapshots=[state(n,project) for n in nodes]
        if args.decline_rewards:
            for snapshot in snapshots:
                verify_wallet_free(snapshot)
        current=snapshots[0]
        view=current["view"]
        summary=([[(j["label"],(j["task"] or "").split("/")[-1]) for j in s["jobs"]] for s in snapshots],
                 list(current["states"].values()),[(g,len(view["candidates"][k]["reviews"])) for k,g in current["gates"].items()])
        if summary!=previous:
            print(round(time.monotonic()-start,1),summary,flush=True)
            previous=summary
        for snapshot in snapshots:
            for entry in snapshot["activity"][:6]:
                if (entry["error"] or "waiting for free memory" in entry["message"]) and entry["message"] not in seen:
                    seen.add(entry["message"])
                    print("Recovery",entry["message"][:320],flush=True)
        if overlap is None:
            overlap = concurrent_writes(owner.device["id"], nodes[1].device["id"],
                                        snapshots[0], snapshots[1], lambda: state(owner, project))
            if args.interrupt and overlap:
                stopped = overlap[1]
                nodes[1].rpc("stop_local")
                print("Interrupted one active writer",flush=True)
        if args.interrupt and stopped is None and any(s["view"]["candidates"] for s in snapshots):
            raise RuntimeError("No concurrent tasks observed before the first proposal")
        if view["tasks"]:
            tasks={t["work"]["key"]:t for t in view["tasks"].values()}
            if args.broad:
                def describe(t):return (t["work"]["title"]+" "+" ".join(t["work"]["criteria"])).lower()
                initial=[t for t in tasks.values() if not t["work"]["depends"]]
                guide=[t for t in tasks.values() if t["work"]["depends"]]
                first=[t for t in initial if "sunrise" in describe(t)]
                second=[t for t in initial if "moonrise" in describe(t)]
                if len(initial)!=2 or len(first)!=1 or len(second)!=1 or first==second or len(guide)!=1:
                    raise RuntimeError("Missing passenger information in the proposed plan: "+str([t["work"] for t in tasks.values()])[:2000])
                a,b,c=first[0],second[0],guide[0]
                if any("did not pass validation" in m["message"] for s in snapshots for m in s["activity"]):
                    raise RuntimeError("Planner did not produce the graph")
            else:
                if set(tasks)!={"work1","work2","work3"}:raise RuntimeError("Incorrect plan")
                a,b,c=[tasks["work"+str(i)] for i in (1,2,3)]
            if set(c["work"]["depends"])!={a["id"],b["id"]}:raise RuntimeError("Missing dependency")
            if (not a["accepted"] or not b["accepted"]) and current["states"][c["id"]]!="blocked":
                raise RuntimeError("Dependent task started early")
            if all(t["accepted"] for t in (a,b,c)) and all(
                    list(s["states"].values()).count("completed")==3 for s in snapshots):
                break
        time.sleep(.4)
    else:
        raise RuntimeError("Timed out. "+str([s["activity"][:3] for s in snapshots]))
    verify_reviewed_sections(owner, project, view["candidates"].values(), a["id"], b["id"])
    before=[t["accepted"] for t in (a,b,c)]
    writers=set()
    approvals=0
    assessments=0
    for task in (a,b,c):
        result=view["candidates"][task["accepted"]]
        votes=result["reviews"]
        print(task["work"]["key"],result["risk"],len(votes),"reviews",flush=True)
        approvals+=verify_votes(task, result, view["agents"], nodes[2].device["id"])
        assessments+=len(votes)
        if [f["check"] for f in result["checks"] if f["passed"]]!=["scope"]:
            raise RuntimeError("Missing validation of the document scope")
        if any(not v["evidence"].strip() or v.get("reruns") for v in result["reviews"].values()):
            raise RuntimeError("Expected independent assessments without invented repository checks")
        if task is not c:
            writers.add(view["agents"][view["attempts"][result["attempt"]]["agent"]]["node"])
        text=owner.rpc("evidence",project=project,object=result["artifact"])["summary"]
        for vote in votes.values():
            observation,separator,quote=vote["evidence"].rpartition("\n\n“")
            if not separator or not observation.strip() or not quote.endswith("”") or quote[:-1]!=text.strip():
                raise RuntimeError("Reviewer did not cite the actual source document")
        print(task["work"]["key"],text[:600],flush=True)
        required=["sunrise","alder","birch"] if task is a else ["moonrise","birch","cedar"] if task is b else ["sunrise","moonrise","alder","birch","cedar"]
        lower=text.lower().strip()
        if any(word not in lower for word in required):raise RuntimeError("Missing route information")
        if any(c.isdigit() for c in text) or any(token in lower for token in (
                "a short station notice","combined passenger guide naming","midland","platform number","i will","write a ")):
            raise RuntimeError("Unverified details or assignment restated as a deliverable")
        if "alder" in lower and lower.index("alder")>lower.index("birch") or "cedar" in lower and lower.index("cedar")<lower.index("birch"):
            raise RuntimeError("Check direction of travel")
        for peer in nodes:
            out=root/f'{peer.device["id"]}-{task["work"]["key"]}.txt'
            cmd=peer.command+["document",project,task["accepted"],str(out)]
            subprocess.run(cmd,check=True,stdout=subprocess.DEVNULL,timeout=10)
            if out.read_text()!=text or out.stat().st_mode&0o077:
                raise RuntimeError("Incorrect document content or file permissions")
            if subprocess.run(cmd,capture_output=True,timeout=10).returncode==0:
                raise RuntimeError("Overwrote an existing document")
    if not overlap or {job[0] for job in overlap} != {a["id"], b["id"]}:
        raise RuntimeError("Expected overlapping writes on the two independent tasks")
    if args.interrupt:
        prior = view["attempts"][stopped[1]]
        if (prior["task"] != stopped[0] or not prior["suspended"] or not prior["checkpoint"]
                or view["agents"][prior["agent"]]["node"] != nodes[1].device["id"]
                or writers != {owner.device["id"]} or current["metrics"]["recovered"] < 1):
            raise RuntimeError("Interrupted task did not recover with a second writer")
    elif len(writers)!=2:raise RuntimeError("Expected contributions from both writers")
    if current["metrics"]["objectives"]!=1:raise RuntimeError("Missing completion metric")
    owner.rpc("pause",project=project,paused=True)
    owner.rpc("reopen",project=project,task=a["id"],round=a["round"],accepted=a["accepted"],
              reason="An upstream passenger notice requires additional review.")
    for _ in range(120):
        results=[state(n,project) for n in nodes]
        if all(snapshot["states"].get(c["id"])=="blocked" and snapshot["view"]["paused"] for snapshot in results):break
        time.sleep(.5)
    for snapshot in results:
        if [snapshot["states"][t["id"]] for t in (a,b,c)]!=["reopened","completed","blocked"]:
            raise RuntimeError("Regression did not invalidate exactly its dependents")
        if [snapshot["gates"][cid] for cid in before]!=["stale","published","stale"]:
            raise RuntimeError("Prior approval survived changed prerequisite")
        if snapshot["metrics"]["objectives"] or snapshot["metrics"]["regressions"]!=1:
            raise RuntimeError("Dependent work was incorrectly charged for an upstream regression")
    for n in nodes:
        n.stop()
        n.start()
        latest=state(n,project)
        if args.decline_rewards:
            verify_wallet_free(latest)
        for i in (0,1,2):
            out=root/f'export-{n.device["id"]}-{i}.txt'
            result=subprocess.run(n.command+["document",project,before[i],str(out)],capture_output=True,timeout=10)
            if (result.returncode==0)!=(i==1) or out.is_file()!=(i==1):
                raise RuntimeError("Restored device cannot distinguish an obsolete document from the accepted one")
        if latest["states"].get(c["id"])!="blocked" or not latest["view"]["paused"]:
            raise RuntimeError("Invalidation lost at restart")
    if args.decline_rewards:
        print("All three nodes retained reward opt-out after restart.", flush=True)
    print(json.dumps({"parallel":True,"concurrent_writers":len(overlap),"writers":len(writers),
                      "tasks":3,"approvals":approvals,"assessments":assessments,
                      "integrated_documents":3,"regression_reopened":1,"dependents_invalidated":1,
                      "interrupted":args.interrupt,"model_planned":args.broad,"external_accounts":0}),flush=True)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for flag in ["daemon","vm","worker","image","weights"]:
        parser.add_argument("--"+flag,type=Path,required=True)
    parser.add_argument("--broad",action="store_true",help="Plan the objective with a model on a remote peer instead of providing an outline")
    parser.add_argument("--interrupt",action="store_true",help="Stop one node mid-task and require recovery on another")
    from verify_install import add_activity_option
    add_activity_option(parser)
    parser.add_argument("--decline-rewards", action="store_true",
                        help="Decline KITH on each new node and verify the choice through work and restarts")
    parser.add_argument("--timeout", type=int, help="Overall work deadline, including idle time")
    args=parser.parse_args()
    if args.timeout is None:
        args.timeout = 1800 if args.while_active else 2400
    with tempfile.TemporaryDirectory(prefix="kr-objective-") as tmp, private_home(tmp) as root, ExitStack() as stack:
        run(args,root,stack)


if __name__=="__main__":
    main()
