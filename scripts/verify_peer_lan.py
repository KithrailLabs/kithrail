#!/usr/bin/env python3
"""Exercise direct QUIC, owner loss and revocation across separate Linux guests.

Requires trusted local builds and the two pinned Alpine archives. No relay,
provider account, task execution, host-facing peer socket or shared directory.
"""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import secrets
import tempfile
import time

from lan_appliance import ARCH, Peer, assemble
from lan_switch import Switch
from soak import full_history
from verify_peer_os import check


def snapshot(node, project=None):
    state = node.rpc("status", **({"project": project} if project else {}))
    check(state["network"] and not state["loopback_only"] and not state["custom_network"]
          and not state["accounts"] and not state["bindings"] and not state["jobs"]
          and not state["contribution"]["enabled"] and not state.get("enrolled"),
          "Unexpected connection or contribution settings")
    if project is not None:
        policy = state["policy"]
        spec = state["view"]["spec"]
        check(not spec["repos"] and not spec["publish"] and not policy["allow_publish"],
              "Unexpected repository or publication grant")
        for grant in policy["grants"].values():
            check(grant["role"] == "owner" or
                  (grant["role"] == "contributor" and not grant["trusted"]),
                  "Unexpected contributor privileges")
    return state


def note(node, project, title):
    node.rpc("note", project=project, note=dict(title=title, text="Keep each signed input",
                                               evidence=[], alternatives=[], links=[]))


def converge(nodes, project, count, *, paused=False, deadline=60):
    start = time.monotonic()
    report_at = 4
    while True:
        states = [snapshot(n, project) for n in nodes]
        elapsed = time.monotonic() - start
        if elapsed > deadline:
            counts = [(n.index, s["decision_count"], s["view"]["paused"]) for n, s in zip(nodes, states)]
            raise RuntimeError(f"Expected {count} decisions with pause={paused}. Received {counts}")
        ready = all(s["decision_count"] == count and s["view"]["paused"] == paused for s in states)
        if ready and len({s["decision_digest"] for s in states}) == 1:
            check(all(not s["view"]["conflicts"] for s in states), "Unexpected conflict")
            return elapsed
        if elapsed >= report_at:
            for n, s in zip(nodes, states):
                links = [dict(online=v["online"], error=v["error"], duration_ms=v["last_pull_ms"],
                              pulling=v["pulling_since"] is not None, reconnects=v["reconnects"])
                         for v in s["links"].values()]
                print(json.dumps(dict(waiting=n.index, decisions=s["decision_count"], expected=count,
                                      elapsed=round(elapsed, 3), ethernet=n.counters(), links=links)), flush=True)
            report_at += 15
        time.sleep(.2)


def enroll(nodes):
    owner, a, b = nodes
    check(len({n.device["id"] for n in nodes}) == len(nodes), "Duplicate devices")
    for node in nodes:
        first = snapshot(node)
        check(not first["projects"], "Expected an empty test profile")
        limits = first["resource_limits"]
        # The disposable profile is on a 192 MiB memory volume.
        limits["max_cache_mib"] = 16
        limits["guest"]["min_free_mib"] = 32
        node.rpc("contribute", settings=first["contribution"], limits=limits, expected=first["limits_hash"])
    spec = dict(version=1, name="LAN rehearsal", vision="Preserve all inputs", allowed_providers=["local"])
    project = owner.rpc("create", spec=spec)["project"]
    owner.rpc("create", spec=dict(spec, name="Owner only"))
    for peer in (a, b):
        grant = dict(device=peer.device, role="contributor", trusted=False, expires=0)
        packet = owner.rpc("invite", project=project, grant=grant, ttl=3600)
        check(peer.rpc("join", **packet)["project"] == project, "Different project")
        # The two contributors never receive one another's ticket from this runner.
        peer.rpc("pair", ticket=packet["ticket"])
    initial = secrets.token_hex(16)
    note(owner, project, initial)
    converge(nodes, project, 1)
    for peer in (a, b):
        check([p["id"] for p in snapshot(peer)["projects"]] == [project], "Unshared project disclosed")
    return project, initial


def history(nodes, project, titles):
    def inspect(items):
        expected = {title: dict(title=title, text="Keep each signed input",
                                evidence=[], alternatives=[], links=[]) for title in titles}
        check(len(expected) == len(items) and {item["title"]: item for _, item in items} == expected,
              "Different decision contents after recovery")

    digests = {full_history(n, project, len(titles), inspect) for n in nodes}
    check(len(digests) == 1, "Ordered histories differ")


def revoke(nodes, project, titles):
    owner, retained, removed = nodes
    # The same pair of endpoints must continue to serve a different project.
    separate = owner.rpc("create", spec=dict(version=1, name="Still shared",
                                             vision="Keep access separate"))["project"]
    grant = dict(device=removed.device, role="contributor", trusted=False, expires=0)
    packet = owner.rpc("invite", project=separate, grant=grant, ttl=3600)
    check(removed.rpc("join", **packet)["project"] == separate, "Unexpected second project")
    removed.rpc("pair", ticket=packet["ticket"])
    other_titles = [secrets.token_hex(16)]
    note(removed, separate, other_titles[0])
    converge([owner, removed], separate, 1)
    previous = owner.rpc("ticket", project=project)
    secret = secrets.token_hex(24)
    removed.link(False)
    try:
        owner.rpc("revoke", project=project, device=removed.device["id"])
        note(owner, project, secret)
        converge([owner, retained], project, len(titles) + 1)
        check(snapshot(removed, project)["decision_count"] == len(titles), "Expected an offline peer")
    finally:
        start = time.monotonic()
        removed.link(True)
    while True:
        current = snapshot(removed)
        check(secret not in json.dumps(current), "Post-revocation record disclosed")
        available = {p["id"] for p in current["projects"]}
        check(separate in available, "Lost access to the unrelated project")
        elapsed = time.monotonic() - start
        check(elapsed <= 60, "Signed revocation did not reach removed peer")
        if project not in available:
            break
        time.sleep(.25)
    removed.restart()
    for op, request in [("pair", dict(ticket=previous)), ("decisions", dict(project=project, before=None)),
                        ("note", dict(project=project, note=dict(title="Removed peer", text="Must be denied",
                                                                evidence=[], alternatives=[], links=[])))]:
        try:
            removed.rpc(op, **request)
        except RuntimeError as error:
            check(str(error) == "device has no active project grant",
                  f"{op} failed for a reason other than membership")
            continue
        raise ValueError(f"Removed peer still has {op} access")
    check([p["id"] for p in snapshot(removed)["projects"]] == [separate],
          "Wrong project permissions after restart")
    check([p["id"] for p in snapshot(retained)["projects"]] == [project],
          "Other project became visible to the wrong contributor")
    for node in (removed, owner):
        other_titles.append(secrets.token_hex(16))
        note(node, separate, other_titles[-1])
    converge([owner, removed], separate, len(other_titles))
    history([owner, removed], separate, other_titles)
    history([owner, retained], project, [*titles, secret])
    return elapsed


def exercise(nodes, rounds):
    project, initial = enroll(nodes)
    titles = [initial]
    worst = 0.
    for i in range(rounds):
        isolated = nodes[i % 3]
        connected = [n for n in nodes if n is not isolated]
        isolated.link(False)
        try:
            fresh = [secrets.token_hex(16) for _ in nodes]
            for node, title in zip(nodes, fresh):
                note(node, project, title)
            # The first round needs a direct path between both contributors.
            # A reconnect through the owner must never mask a missing path.
            converge(connected, project, len(titles) + 2)
            if i == 0:
                nodes[0].rpc("pause", project=project, paused=True)
            isolated.restart()
            current = snapshot(isolated, project)
            check(current["decision_count"] == len(titles) + 1, "Offline write lost or link remained up")
            if i == 0:
                check(current["view"]["paused"] and
                      all(not snapshot(p, project)["view"]["paused"] for p in connected),
                      "Owner pause not local to the partition")
        finally:
            start = time.monotonic()
            isolated.link(True)
        titles.extend(fresh)
        converge(nodes, project, len(titles), paused=i == 0, deadline=60 - (time.monotonic() - start))
        recovery = time.monotonic() - start
        worst = max(worst, recovery)
        if i == 0:
            nodes[0].rpc("pause", project=project, paused=False)
            converge(nodes, project, len(titles))
        print(json.dumps(dict(round=i + 1, disconnected=isolated.index,
                              decisions=len(titles), recovery_seconds=round(recovery, 3))), flush=True)
    history(nodes, project, titles)
    elapsed = revoke(nodes, project, titles)
    check(all(n.dropped == 0 for n in nodes), "Unexpected packet on a control console")
    return dict(result="passed", peers=len(nodes), decisions=len(titles) + 1, other_project_decisions=3,
                link_retries=sum(n.link_retries for n in nodes),
                restarts=rounds + 1, longest_recovery_seconds=round(worst, 3),
                revocation_seconds=round(elapsed, 3))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux", type=Path, required=True, help="Native static Linux daemon")
    parser.add_argument("--bridge", type=Path, required=True, help="Static lan_peer example")
    parser.add_argument("--x86-linux", type=Path, help="On ARM64, use this x86-64 daemon for the last peer")
    parser.add_argument("--x86-bridge", type=Path, help="Matching x86-64 lan_peer example")
    parser.add_argument("--cache", type=Path, required=True, help="Pinned Alpine archives")
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--fault", choices=("partition", "carrier"), default="partition",
                        help="Drop all frames at a private switch, or toggle the virtual cable")
    args = parser.parse_args()
    if not 1 <= args.rounds <= 1000:
        parser.error("Choose 1 to 1000 partition rounds")
    if bool(args.x86_linux) != bool(args.x86_bridge) or (args.x86_linux and ARCH != "aarch64"):
        parser.error("Supply both x86-64 executables on an ARM64 host")
    with tempfile.TemporaryDirectory(prefix="kr-lan-") as directory, ExitStack() as cleanup:
        tmp = Path(directory)
        assemble(tmp, args.cache, args.linux, args.bridge, ARCH)
        architectures = [ARCH] * 3
        if args.x86_linux:
            architectures[-1] = "x86_64"
            assemble(tmp, args.cache, args.x86_linux, args.x86_bridge, "x86_64")
        switch = None
        if args.fault == "partition":
            switch = Switch(tmp)
            cleanup.callback(switch.close)
        peers = []
        for i, arch in enumerate(architectures):
            node = Peer(tmp, i, arch, switch)
            cleanup.callback(node.close)
            peers.append(node)
        if switch is not None:
            switch.start()
        result = exercise(peers, args.rounds)
        result["architectures"] = architectures
        result["fault"] = args.fault
        if switch is not None:
            result.update(switch.result())
            check(result["partitions"] == args.rounds + 1, "Missing partition")
            switch.close()
        for node in reversed(peers):
            node.shutdown()
    print(json.dumps(result), flush=True)


if __name__ == "__main__":
    main()
