"""Exercise simultaneous pair requests and background reconciliation on three local daemons.

The test creates disposable loopback nodes without access to a provider,
working checkout or publisher. It leaves their per-device limits in place.
"""
import argparse
import concurrent.futures
import json
from pathlib import Path
import tempfile
import time

from soak import Node, converge


def connect(nodes, project):
    # Exchange current addresses under the final roster. The first invitation
    # may predate the second. Fetch the full policy before the all-to-all step.
    ticket = nodes[0].rpc("ticket", project=project)
    for peer in nodes[1:]:
        peer.rpc("pair", ticket=ticket)
    tickets = [peer.rpc("ticket", project=project) for peer in nodes]
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(nodes)) as pool:
        def pair(index):
            for j, other in enumerate(tickets):
                if j != index:
                    nodes[index].rpc("pair", ticket=other)

        list(pool.map(pair, range(len(nodes))))


def add_note(node, project, index, sequence):
    node.rpc("note", project=project, note=dict(title=f"Decision {index} of {sequence}",
             text=f"Keep the regression check for workspace {index}, round {sequence}.",
             evidence=[], alternatives=[], links=[]))


def exercise(nodes, args):
    owner = nodes[0]
    shared = []
    owner.rpc("create", spec=dict(version=1, name="Private", vision="Stay on this node"))
    started = time.monotonic()
    restarts = 0
    for index in range(args.projects):
        if index and index % args.restart_every == 0:
            for node in nodes:
                node.stop(crash=True)
            for node in nodes:
                node.start()
                restarts += 1
        project = owner.rpc("create", spec=dict(version=1, name=f"Workspace {index}",
                                                 vision="Verify independent work"))["project"]
        for peer in nodes[1:]:
            grant = dict(device=peer.device, role="contributor", trusted=False, expires=0)
            peer.rpc("join", **owner.rpc("invite", project=project, grant=grant, ttl=3600))
        connect(nodes, project)
        add_note(nodes[index % len(nodes)], project, index, 1)
        shared.append(project)
        if len(shared) % 10 == 0:
            print(json.dumps(dict(paired=len(shared), restarts=restarts)), flush=True)

    # Trigger simultaneous project-specific wakes. Rely on normal signed
    # synchronization for every note after the initial connection.
    for index, project in enumerate(shared):
        add_note(nodes[(index + 1) % len(nodes)], project, index, 2)
    burst = time.monotonic()
    for project in reversed(shared):
        remaining = args.deadline - (time.monotonic() - burst)
        if remaining <= 0:
            raise TimeoutError("Backlogged projects failed to converge")
        converge(nodes, project, 2, deadline=remaining)
    for i, node in enumerate(nodes):
        if len(node.rpc("status")["projects"]) != args.projects + int(i == 0):
            raise ValueError("Project set differs from the signed membership")
    print(json.dumps(dict(projects=len(shared), notes=2 * len(shared), devices=len(nodes),
                          restarts=restarts, converged=True,
                          burst_seconds=round(time.monotonic() - burst, 2),
                          seconds=round(time.monotonic() - started, 2))), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--projects", type=int, default=36)
    parser.add_argument("--restart-every", type=int, default=12)
    parser.add_argument("--deadline", type=int, default=180)
    args = parser.parse_args()
    if not (1 <= args.projects <= 90 and args.restart_every > 0 and args.deadline > 0):
        parser.error("Use 1 to 90 projects with a positive restart interval and convergence deadline")
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="kr-many-") as directory:
        nodes = []
        try:
            for name in ("owner", "author", "reviewer"):
                nodes.append(Node(Path(directory).resolve(), binary, name, loopback=True))
            exercise(nodes, args)
        finally:
            for node in nodes:
                node.stop()


if __name__ == "__main__":
    main()
