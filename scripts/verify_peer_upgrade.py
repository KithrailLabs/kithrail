#!/usr/bin/env python3
"""Rehearse an upgrade from schema 4, 5 or 6 with three disposable loopback peers."""
import argparse
import json
import secrets
import subprocess
import tempfile
import time
from pathlib import Path

from soak import Node, converge, full_history
from verify_install import profile_schema


def require(ok, problem):
    if not ok:
        raise RuntimeError(problem)


def version(binary):
    return subprocess.check_output([binary, "--version"], text=True, timeout=20).strip()


def rehearse(root, previous, current, nodes):
    expected_schema = profile_schema(version(previous).split()[-1])
    require(4 <= expected_schema < profile_schema(version(current).split()[-1]),
            "Expected a supported earlier schema and a newer destination")
    for i in range(3):
        nodes.append(Node(root, previous, f"peer{i}", mode="local"))
    owner = nodes[0]
    spec = dict(version=1, name="Rolling upgrade", vision="Preserve controls and decisions")
    project = owner.rpc("create", spec=spec)["project"]
    hidden = owner.rpc("create", spec=dict(spec, name="Owner only"))["project"]
    for peer in nodes[1:]:
        grant = dict(device=peer.device, role="contributor", trusted=False, expires=0)
        peer.rpc("join", **owner.rpc("invite", project=project, grant=grant, ttl=3600))
    for peer in nodes[1:]:
        peer.rpc("pair", ticket=owner.rpc("ticket", project=project))
    for peer in nodes:
        for other in nodes:
            if peer is not other:
                peer.rpc("pair", ticket=other.rpc("ticket", project=project))
    converge(nodes, project, 0)
    expected = set()
    copies = []
    receipts = []

    def write(peer):
        value = secrets.token_hex(32)
        peer.rpc("note", project=project, note=dict(title=f"Decision {len(expected) + 1}",
                 text=value, evidence=[], alternatives=[], links=[]))
        expected.add(value)

    def inspect(s):
        require(s["loopback_only"], "A peer is exposed beyond loopback")
        require(not (s["accounts"] or s["bindings"] or s["jobs"] or s["contribution"]["enabled"]
                     or s["contribution"].get("allow_publish")), "Execution unexpectedly enabled")
        return s["view"]

    def wait(paused, org):
        until = time.monotonic() + 60
        while time.monotonic() < until:
            states = [peer.rpc("status", project=project) for peer in nodes]
            views = [inspect(s) for s in states]
            require(all({p["id"] for p in s["projects"]} == ({project, hidden} if i == 0 else {project})
                        for i, s in enumerate(states)),
                    "Project scope changed")
            if (all(v["paused"] == (paused or org) and v["project_paused"] == paused and
                    v["organization_paused"] == org and not v["conflicts"] for v in views)
                    and all(s["decision_count"] == len(expected) for s in states)
                    and len({s["decision_digest"] for s in states}) == 1):
                def check(records):
                    require({r[1]["text"] for r in records} == expected, "History diverged")
                require(len({full_history(n, project, len(expected), check) for n in nodes}) == 1,
                        "Decision order diverged")
                return views
            time.sleep(.25)
        raise RuntimeError("Peering or pause propagation timed out")

    def verify_controls():
        # Data convergence alone says nothing about which pause a peer saw.
        until = time.monotonic() + 60
        while time.monotonic() < until:
            seen = []
            for peer in nodes:
                status = peer.rpc("status", project=project)
                inspect(status)
                for other in nodes:
                    if peer is other:
                        continue
                    entry = (status.get("confirmations") or {}).get(other.device["id"])
                    if entry and entry["current_control"]:
                        seen.append(entry["receipt"])
            if len(set(seen)) == 6 and not set(seen).intersection(receipts):
                receipts.extend(seen)
                return
            time.sleep(.4)
        raise RuntimeError("Missing fresh signed control confirmations")

    for peer in nodes:
        write(peer)
    wait(False, False)
    owner.rpc("pause", project=project, paused=True)
    owner.rpc("pause", project=None, paused=True)
    before = wait(True, True)
    print("Legacy peers converged with both controls set", flush=True)
    for index, peer in enumerate(nodes):
        peer.stop(crash=index == 1)
        peer.command[0] = current
        peer.start()
        view = inspect(peer.rpc("status", project=project))
        backup = peer.rpc("status", project=project)["upgrade_backup"]
        require(backup and backup["previous_schema"] == expected_schema, "Original encrypted profile missing")
        copies.append(backup)
        saved = peer.path / backup["name"]
        require(saved.stat().st_size == backup["bytes"] and not (saved.stat().st_mode & 0o077),
                "Upgrade backup size or permissions changed")
        checked = json.loads(subprocess.check_output(
            [previous, *peer.command[1:], "verify-backup", saved], cwd=root, timeout=45))
        migrated = json.loads(subprocess.check_output(
            [current, *peer.command[1:], "verify-backup", saved], cwd=root, timeout=45))
        require(migrated["verified"] and not migrated["installed"] and migrated["device"] == peer.device["id"],
                "New daemon could not independently restore a temporary copy of the earlier backup")
        require(checked["verified"] and not checked["installed"] and checked["device"] == peer.device["id"]
                and project in checked["projects"], "Previous daemon could not verify its backup")
        require(view["paused"] and view["project_paused"] and view["organization_paused"],
                "A pause was lost on upgrade")
        require(view.get("project_control") and view.get("organization_control"),
                "Pre-upgrade pause has no event identity")
        write(peer)
        write(nodes[(index + 1) % 3])
        views = wait(True, True)
        require(all(v["project_control"] == view["project_control"]
                    and v["organization_control"] == view["organization_control"]
                    for v in views[:index+1]), "Control event changed")
    verify_controls()
    owner.rpc("pause", project=None, paused=False)
    wait(True, False)
    require(not owner.rpc("status", project=hidden)["view"]["paused"], "Organization resume failed")
    options = dict(project=project, proposal=dict(mode="independent",
                   groups=[[n.device["id"]] for n in nodes], exclude=[]))
    preview = owner.rpc("review_groups", **options)
    require(preview["ready"], "Roster preview failed")
    owner.rpc("review_groups", **options, confirm=preview["approval"])
    for peer in nodes:
        if peer is not owner:
            peer.rpc("pair", ticket=owner.rpc("ticket", project=project))
    converge(nodes, project, len(expected))
    after = wait(True, False)
    for peer in nodes:
        status = peer.rpc("status", project=project)
        require(status["policy"]["public_reviews"] == preview["proposed"], "Operator roster changed")
    owner.rpc("pause", project=project, paused=False)
    wait(False, False)
    require(after[0]["epoch"] == before[0]["epoch"] + 1, "Policy did not advance exactly once")
    for peer in nodes:
        peer.stop(crash=True)
    for peer in reversed(nodes):
        peer.start()
    for peer in nodes:
        write(peer)
    converge(nodes, project, len(expected))
    final = wait(False, False)
    verify_controls()
    for peer, saved in zip(nodes, copies):
        status = peer.rpc("status", project=project)
        require(status["upgrade_backup"] == saved and status["policy"]["public_reviews"] == preview["proposed"],
                "Migration repeated or policy lost on restart")
        require(len(list(peer.path.glob("before-v*-*.kithrail-db"))) == 1, "Extra migration copies")
    require(final[0]["epoch"] == after[0]["epoch"], "Policy changed on restart")
    print(json.dumps(dict(previous=version(previous), current=version(current),
                          peers=len(nodes), decisions=len(expected), epoch=final[0]["epoch"],
                          older_backups=len(copies), confirmations=len(receipts))))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("--current", "--previous"):
        parser.add_argument(name, required=True, type=Path)
    args = parser.parse_args()
    if args.previous.samefile(args.current):
        parser.error("provide separate trusted builds of the old and new daemons")
    with tempfile.TemporaryDirectory(prefix="kr-roll-") as name:
        nodes = []
        try:
            rehearse(Path(name).resolve(), args.previous.resolve(strict=True),
                      args.current.resolve(strict=True), nodes)
        finally:
            for peer in nodes:
                peer.stop()


if __name__ == "__main__":
    main()
