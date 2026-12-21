#!/usr/bin/env python3
"""Stress the real daemon with signed plans larger than the local control frame."""
import argparse
import json
from pathlib import Path
import tempfile
import time
from soak import Node


def check_revision(node, project, previous, criteria):
    """Replace one plan, crash at acknowledgement and check the restored graph."""
    first = next(iter(previous["view"]["tasks"].values()))
    oid = first["objective"]
    original = {key for key, t in previous["view"]["tasks"].items() if t["objective"] == oid}
    assert len(original) == 16
    node.rpc("steer", project=project, objective=oid, revision=1, title="Move this line to a new platform")
    try:
        node.rpc("steer", project=project, objective=oid, revision=1, title="Reapply an obsolete instruction")
    except RuntimeError as error:
        if "objective changed" not in str(error):
            raise
    else:
        raise AssertionError("A stale instruction replaced a newer objective")
    updated = ["Use the new platform"] + criteria[1:]
    tasks = [dict(key="station0", title="New platform", domain="design", criteria=updated, depends=[]),
             dict(key="station1", title="Update connecting line", domain="design",
                  criteria=updated, depends=["station0"])]
    node.rpc("plan", project=project, objective=oid, revision=2, tasks=tasks)
    node.stop(crash=True)
    started = time.monotonic()
    node.start()
    state = node.rpc("status", project=project)
    elapsed = time.monotonic() - started
    assert state["compact"] and not any(state[k] for k in ("jobs", "accounts", "bindings"))
    assert state["view"]["objectives"][oid]["revision"] == 2
    fresh = f"{oid}/2/station0"
    dependent = f"{oid}/2/station1"
    expected = {key: "superseded" if key in original else status
                for key, status in previous["states"].items()}
    expected.update({fresh: "ready", dependent: "blocked"})
    assert state["states"] == expected
    assert state["view"]["tasks"][dependent]["work"]["depends"] == [fresh]
    assert not any(t["work"]["criteria"] for t in state["view"]["tasks"].values())
    for task, wanted in [(f"{oid}/1/station0", criteria), (fresh, updated)]:
        focus = node.rpc("status", project=project, focus=task)
        assert focus["view"]["tasks"][task]["work"]["criteria"] == wanted
    print(f"Restored {len(expected)} tasks in {elapsed:.2f}s after interruption. "
          "The new dependency and both revisions survived. Stale steering was rejected.")


def exercise(args, root):
    client = Node(root, args.binary.resolve(strict=True), "state", mode="offline")
    try:
        start = time.monotonic()
        project = client.rpc("create", spec=dict(version=1, name="Large project", vision="Timetables"))["project"]
        criteria = [f"Requirement {i} " + "schedule " * 208 for i in range(20)]
        expected = {}
        for index in range(args.plans):
            oid = client.rpc("objective", project=project, title=f"Connect line {index}")["objective"]
            tasks = []
            for part in range(16):
                key = "station" + str(part)
                task = dict(key=key, title=f"Line {index}, station {part}", domain="design",
                            criteria=criteria, depends=["station0"] if part % 2 else [])
                expected[f"{oid}/1/{key}"] = task
                tasks.append(task)
            client.rpc("plan", project=project, objective=oid, revision=1, tasks=tasks)
        count = len(expected)
        print(f"Signed {count} tasks in {time.monotonic() - start:.2f}s, {count * len(json.dumps(criteria))} bytes of criteria", flush=True)
        start = time.monotonic()
        overview = client.rpc("status", project=project)
        seconds = time.monotonic() - start
        size = len(json.dumps(overview, separators=(",", ":")))
        print(f"Status took {seconds:.3f}s, {size} bytes", flush=True)
        assert set(overview["view"]["tasks"]) == set(expected)
        assert list(overview["states"].values()).count("blocked") == count // 2
        assert list(overview["states"].values()).count("ready") == count // 2
        assert not overview["accounts"] and not overview["jobs"] and not overview["bindings"]
        assert overview["compact"] and size < 4 * 1024 * 1024
        for task in [next(iter(expected)), list(expected)[-1]]:
            detail = client.rpc("status", project=project, focus=task)
            assert detail["focus"] == task
            assert detail["view"]["tasks"][task]["work"]["criteria"] == criteria
            assert all(not t["work"]["criteria"] for key, t in detail["view"]["tasks"].items() if key != task)
        print("Every task is addressable and both detail reads returned full criteria.")
        if args.recovery:
            check_revision(client, project, overview, criteria)
    finally:
        client.stop()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--plans", type=int, default=32)
    parser.add_argument("--recovery", action="store_true", help="Steer a large project and crash the test daemon")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run without Python optimization so every assertion is active")
    if args.plans < 4:
        parser.error("Use at least four plans to exercise the compact dashboard")
    with tempfile.TemporaryDirectory(prefix="kr-scale-") as folder:
        exercise(args, Path(folder).resolve())
