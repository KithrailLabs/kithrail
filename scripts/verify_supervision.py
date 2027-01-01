#!/usr/bin/env python3
"""Verify local consent and signed peer supervision using three private daemons.

The controlled machine enables an empty contribution queue. It has no checkout,
provider, wallet, active worker or spending permission. All peer sockets use
loopback. This exercises CLI parsing, persistence and disposal separately from
the in-process transport and native dialog tests.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
from soak import Node, converge, private_home
from verify_multiproject import connect


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def cli(node, *args, denied=False):
    result = subprocess.run(node.command + list(args), cwd=node.path,
                            stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
    if denied:
        require(result.returncode != 0 and b"Usage:" not in result.stderr,
                "a denied action succeeded or the command format was wrong")
        return None
    if result.returncode:
        # Avoid recording the command line or signed confirmations.
        raise RuntimeError(f"{args[0]} failed on {node.path.name}: " +
                           result.stderr.decode(errors="replace")[-250:])
    return json.loads(result.stdout)


def exercise(nodes):
    target, controller, outsider = nodes
    p = target.rpc("create", spec=dict(version=1, name="Shared", vision="Check activity"))["project"]
    private = target.rpc("create", spec=dict(version=1, name="Private", vision="Local only"))["project"]
    for n in nodes:
        n.rpc("rewards", request={"action": "disable"})
    for n in nodes[1:]:
        grant = dict(device=n.device, role="executor", trusted=True, expires=0)
        n.rpc("join", **target.rpc("invite", project=p, grant=grant, ttl=3600))
    target.rpc("pause", project=p, paused=True)
    tid, cid, xid = (n.device["id"] for n in nodes)
    roster = ["review-groups", p, "--group", tid + "," + cid, "--group", xid]
    preview = cli(target, *roster)
    require(preview["ready"], "project unexpectedly ineligible for test affiliation")
    cli(target, *roster, "--confirm", preview["approval"])
    target.rpc("pause", project=p, paused=False)
    connect(nodes, p)
    converge(nodes, p, 0)
    access = ["supervise", "grant", "--project", p, "--controller", cid, "--minutes", "60"]
    status = ["supervise", "inspect", "--project", p, "--device", tid]
    stop = ["supervise", "stop", "--project", p, "--device", tid]
    cli(controller, *status, denied=True)
    cli(target, *access, "--allow-stop", "--approve",
        cli(target, *access)["approval"], denied=True)
    cli(controller, *status, denied=True)
    first = cli(target, *access, "--approve", cli(target, *access)["approval"])["grant"]
    health = cli(controller, *status)["receipt"]["value"]
    require(health["target"] == tid and health["controller"] == cid and
            health["project"] == p and not health["status"]["can_stop"],
            "incorrect status scope")
    require(set(health["status"]) == {"capacity", "project_jobs", "can_stop",
                                     "approval", "approve_before", "expires_at"} and
            private not in json.dumps(health), "unrequested status fields")
    cli(controller, *stop, denied=True)
    cli(outsider, *status, denied=True)
    cli(target, "supervise", "grant", "--project", p, "--controller", xid, denied=True)
    second = cli(target, *access, "--allow-stop", "--approve",
                 cli(target, *access, "--allow-stop")["approval"])["grant"]
    revoke = ["supervise", "revoke", "--project", p, "--controller", cid, "--expected"]
    cli(target, *revoke, first["id"], denied=True)
    stale = cli(controller, *stop)["receipt"]["value"]["status"]["approval"]
    target.stop(crash=True)
    target.start()
    connect(nodes, p)
    converge(nodes, p, 0)
    cli(controller, *stop, "--approve", stale, denied=True)
    settings = target.rpc("settings")
    require(not settings["bindings"] and not settings["projects"], "test node is not empty")
    settings["contribution"]["enabled"] = True
    target.rpc("configure", settings=settings)
    token = cli(controller, *stop)["receipt"]["value"]["status"]["approval"]
    require(target.rpc("settings")["contribution"]["enabled"], "preview changed target state")
    result = cli(controller, *stop, "--approve", token)["receipt"]["value"]["status"]
    require(result["capacity"] == "disabled", "unexpected signed stop result")
    target.stop()
    target.start()
    connect(nodes, p)
    converge(nodes, p, 0)
    require(not target.rpc("settings")["contribution"]["enabled"], "stop did not persist")
    target.rpc("configure", settings=settings)
    cli(controller, *stop, "--approve", token, denied=True)
    pending = cli(controller, *stop)["receipt"]["value"]["status"]["approval"]
    cli(target, *revoke, second["id"])
    cli(controller, *stop, "--approve", pending, denied=True)
    cli(controller, *status, denied=True)
    require(target.rpc("settings")["contribution"]["enabled"], "revoked access interrupted work")
    target.rpc("stop_local")
    final = cli(target, "supervise", "list")
    expected = ["revoked", "stopped", "stop_requested", "granted", "granted"]
    require(not final["grants"] and [r["event"] for r in final["history"]] == expected,
            "missing, reordered or duplicated local decisions")
    for n in nodes[1:]:
        require(not cli(n, "supervise", "list")["history"], "a local audit log replicated")
    for n in nodes:
        report = n.rpc("status", project=p)
        require(report["loopback_only"] and not report["accounts"] and not report["bindings"]
                and not report["contribution"]["enabled"] and report["rewards"]["state"] == "disabled",
                "unexpected account or delivery surface")
    return dict(daemons=len(nodes), restarts=2, independent_groups=2, accepted_stops=1,
                history_entries=len(expected), denied_requests=11, wallet=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    started = time.monotonic()
    nodes = []
    with tempfile.TemporaryDirectory(prefix="kr-supervise-") as scratch, private_home(scratch) as root:
        os.environ["RUST_LOG"] = "error"
        try:
            for name in ("target", "controller", "outsider"):
                nodes.append(Node(root, binary, name, mode="local"))
            report = exercise(nodes)
        finally:
            for n in nodes:
                n.stop()
    print(json.dumps(dict(report, elapsed=round(time.monotonic() - started, 3))))


if __name__ == "__main__":
    main()
