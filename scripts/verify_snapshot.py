"""Exercise a real offline daemon with a disposable multi-chunk Git snapshot."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import time

from soak import Node


MIB = 1024 * 1024
COUNT = 80


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def project_fixture(node):
    root = node.path.parent / "work"
    folder = root / "data"
    folder.mkdir(parents=True)
    git = ["/usr/bin/git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Fixture",
           "-c", "user.email=offline@example.invalid", "-c", "commit.gpgSign=false"]

    def run(*args):
        subprocess.run(git + list(args), cwd=root, check=True, stdin=subprocess.DEVNULL,
                       env={"HOME": str(node.path.parent), "GIT_CONFIG_NOSYSTEM": "1", "PATH": "/usr/bin:/bin"})

    run("init", "-q", "-b", "main")
    for i in range(COUNT):
        (folder / f"part-{i:02}").write_bytes(bytes([i]) * MIB)
    (folder / ".env").write_text("excluded")
    (folder / "private.txt").write_text("excluded")
    run("add", "data")
    run("commit", "-qm", "Synthetic inputs")
    (folder / "part-00").write_text("local only")
    meta = node.rpc("inspect_repository", root=str(root))
    source = {k:meta[k] for k in ("branch", "revision", "remote", "name")}
    source.update(inputs=["data"], writable=["data"], excluded=["data/private.txt"])
    spec = dict(version=1, name="Snapshot test", vision="Preserve pinned data",
                allowed_providers=["local"], repos=[source],
                checks=[dict(name="input",repo=source["name"],argv=["test","-f","data/part-00"])])
    return node.rpc("import_repository", root=str(root), spec=spec)["project"]


def exercise(node):
    project = project_fixture(node)

    def state():
        s = node.rpc("status", project=project)
        require(not (s["network"] or s["accounts"] or s["bindings"] or s["contribution"]["enabled"]),
                "Unexpected authority in the transfer test")
        return s

    def quota(mib):
        s = state()
        limits = s["resource_limits"]
        limits["max_cache_mib"] = mib
        node.rpc("contribute", settings=s["contribution"], limits=limits, expected=s["limits_hash"])

    def clean():
        s = state()
        require(not s["view"]["snapshot"] and not s["installation"] and not s["artifact_bytes"],
                "A partial snapshot was visible or took up quota after cleanup")

    # The data fits exactly but the extra authenticated envelopes do not.
    quota(COUNT)
    preview = node.rpc("preview_share", project=project)
    token = preview["id"]
    require(preview["total"] == COUNT and preview["bytes"] == COUNT*MIB, "Wrong pinned file set")
    require(len(node.rpc("preview_share", project=project, expected=token, offset=64)["files"]) == 16,
            "Unexpected second inventory page")

    def share():
        return node.rpc("share", project=project, expected=token)

    try:
        share()
    except RuntimeError as error:
        require("cache is full" in str(error), str(error))
    else:
        raise RuntimeError("Encryption exceeded the authorized cache")
    clean()
    quota(COUNT*2)
    reports = []
    for crash in (False, True):
        with ThreadPoolExecutor(max_workers=1) as pool:
            job = pool.submit(share)
            until = time.monotonic() + 60
            while time.monotonic() < until and not job.done():
                s = state()
                active = s["installation"]
                require(s["view"]["snapshot"] is None, "Sent a snapshot before commit")
                if active and active["kind"] == "snapshot" and 0 < active["received"] < active["total"]:
                    require(s["artifact_bytes"] > 0, "Expected a partial encrypted write")
                    reports.append(active["received"])
                    if crash:
                        node.stop(crash=True)
                    else:
                        node.rpc("cancel_install", id=active["id"])
                    break
                time.sleep(.01)
            else:
                raise RuntimeError("Did not observe a partial transfer")
            try:
                job.result(timeout=60)
            except (OSError, struct.error):
                require(crash, "Connection lost during cancellation")
            except RuntimeError as error:
                require(not crash and "cancel" in str(error), str(error))
            else:
                raise RuntimeError("An interrupted share was committed")
        if crash:
            node.start()
        clean()
    signed = share()
    s = state()
    require(signed == s["view"]["snapshot"] and signed["bytes"] == COUNT*MIB, "Incorrect snapshot")
    require(share() == signed and state()["artifact_bytes"] == s["artifact_bytes"], "Duplicate storage")
    print(json.dumps(dict(files=COUNT, cancelled_at=reports[0], crashed_at=reports[1],
                          bytes=signed["bytes"], encrypted_bytes=s["artifact_bytes"], chunks=len(signed["chunks"]),
                          recovered=True, duplicate_bytes=0)), flush=True)


def set_meter(node, limit):
    earlier = node.rpc("physical_limits")
    require(earlier["limits"]["power"] is None, "Unexpected energy policy in test profile")
    limits = dict(power=None, peer_mib_per_minute=limit)
    updated = node.rpc("physical_limits", expected=earlier["expected"], limits=limits)
    require(updated["limits"] == limits and updated["expected"] != earlier["expected"],
            "Transfer settings did not persist a new revision")
    try:
        node.rpc("physical_limits", expected=earlier["expected"], limits=earlier["limits"])
    except RuntimeError as error:
        require("physical limits changed" in str(error), "Unexpected stale-limit error")
    else:
        raise RuntimeError("Stale transfer settings replaced the new allowance")
    return updated


def measured(sample, limit):
    counter = sample["physical_limits"]
    used = counter["payload_bytes"]
    require(counter["limits"]["peer_mib_per_minute"] == limit and 0 <= used <= limit*MIB
            and counter["payload_remaining"] == limit*MIB-used,
            "Transfer ledger escaped the configured rolling limit")
    return used


def metered_window(owner, relay, project, state, limits, wait_for, manifest, target):
    """Exercise a real 60-second receive cap and a forced relay restart."""
    limit = 10  # one complete encrypted eight MiB chunk plus control traffic
    set_meter(relay, limit)
    start = time.monotonic()
    limits(relay, quota=64)
    one = wait_for(relay, "first transfer window", lambda size, links:
        size > manifest and any(link["deferred_bytes"] == target-size for link in links))
    initial = one["artifact_bytes"]
    charged = measured(one, limit)
    require(8*MIB < initial-manifest <= charged, "Expected exactly one metered chunk")
    relay.stop(crash=True)
    relay.start()
    recovered = state(relay)
    require(recovered["artifact_bytes"] == initial and measured(recovered, limit) >= charged,
            "Relay restart lost a chunk or reset its bandwidth ledger")
    relay.rpc("pair", ticket=owner.rpc("ticket", project=project))
    peak, samples = charged, 0
    while True:
        current = state(relay)
        used = measured(current, limit)
        samples += 1
        peak = max(peak,used)
        size = current["artifact_bytes"]
        elapsed = time.monotonic()-start
        require(size >= initial, "Partial snapshot disappeared while waiting")
        if size > initial:
            require(elapsed >= 60 and 8*MIB < size-initial <= used,
                    "A second encrypted chunk bypassed the rolling minute or its durable debit")
            break
        if elapsed > 120:
            raise RuntimeError("Transfer did not resume in the next minute")
        time.sleep(.5)
    cleared = set_meter(relay,None)
    require(cleared["payload_remaining"] is None, "Unexpected continuing transfer cap")
    return dict(limit_mib=limit,first_bytes=initial-manifest,first_charged=charged,
                second_bytes=size-initial,second_charged=used,peak_sampled=peak,samples=samples,
                elapsed=round(elapsed,2),restart_retained=True)


def transfer(root, binary, *, meter=False):
    """Send exactly the permitted snapshot, then finish with its owner offline."""
    nodes = []
    try:
        for name in ("source", "relay", "destination"):
            nodes.append(Node(root, binary, name, mode="local"))
        owner, relay, dest = nodes
        project = project_fixture(owner)

        def state(n):
            s = n.rpc("status", project=project)
            require(s["network"] and s["loopback_only"] and not s["accounts"] and not s["contribution"]["enabled"],
                    "Unexpected authority during peer transfer")
            return s

        def limits(n, *, quota=160, sync=64, reserve=256):
            s = n.rpc("status")
            settings = s["resource_limits"]
            settings.update(max_cache_mib=quota, max_sync_mib=sync)
            settings["guest"]["min_free_mib"] = reserve
            n.rpc("contribute", settings=s["contribution"], limits=settings, expected=s["limits_hash"])

        def wait_for(n, label, test):
            start = time.monotonic()
            while True:
                s = state(n)
                links = [v for v in s["links"].values() if v["project"] == project]
                if s["view"]["snapshot"] and test(s["artifact_bytes"], links):
                    return s
                if time.monotonic() - start > 90:
                    raise RuntimeError(f"{label} timed out with {s['artifact_bytes']} bytes and {links}")
                time.sleep(.25)

        # No phase should grant model, tool or payment access. Metadata may
        # converge while object transfers are paused by the receiving owner.
        limits(relay, reserve=2**32-1)
        limits(dest, sync=0)
        for n in (relay, dest):
            package = owner.rpc("invite", project=project,
                                grant=dict(device=n.device, role="contributor", trusted=False, expires=0),
                                ttl=3600)
            n.rpc("join", **package)
        token = owner.rpc("preview_share", project=project)["id"]
        signed = owner.rpc("share", project=project, expected=token)
        target = state(owner)["artifact_bytes"]
        require(target > COUNT * MIB, "Expected encrypted packets")
        for n in (relay, dest):
            n.rpc("pair", ticket=owner.rpc("ticket", project=project))
            s = wait_for(n, "metadata", lambda size, links: size == 0 and any(
                link["deferred_bytes"] == target and link["largest_deferred"] > 8*MIB for link in links))
            require(s["view"]["snapshot"]["manifest"] == signed["manifest"], "Incorrect manifest")
        require(state(relay)["cache_disk_allowance"] == 0, "Storage floor not applied")

        # The manifest fits this limit, the encrypted 8 MiB chunks do not.
        limits(relay, sync=8)
        small = wait_for(relay, "manifest only", lambda size, links:
                         0 < size < MIB and any(l["deferred"] == len(signed["chunks"]) for l in links))
        extra = {}
        if meter:
            extra["meter"] = metered_window(owner, relay, project, state, limits, wait_for,
                                             small["artifact_bytes"], target)
        limits(relay, quota=64)
        partial = wait_for(relay, "quota", lambda size, links:
                           56*MIB <= size <= 64*MIB and any(l["deferred_bytes"] == target-size for l in links))
        relay.stop(crash=True)
        relay.start()
        require(state(relay)["artifact_bytes"] == partial["artifact_bytes"], "Lost partial download")
        limits(relay)
        relay.rpc("pair", ticket=owner.rpc("ticket", project=project))
        wait_for(relay, "remaining packets", lambda size, _: size == target)

        # With all distinct members signed in, any authorized replica can
        # recover the entire snapshot. The final sender has no local checkout.
        owner.stop(crash=True)
        require(state(dest)["artifact_bytes"] == 0, "Disabled transfers received data")
        limits(dest)
        dest.rpc("pair", ticket=relay.rpc("ticket", project=project))
        final = wait_for(dest, "secondary replication", lambda size, _: size == target)
        require(final["view"]["snapshot"]["manifest"] == signed["manifest"], "Wrong signed snapshot")
        print(json.dumps(dict(peers=3, floor_blocked=True, disabled_blocked=True, manifest_bytes=small["artifact_bytes"],
                              persisted_bytes=partial["artifact_bytes"], complete_bytes=target,
                              recovered_without_owner=True, **extra)), flush=True)
    finally:
        for n in reversed(nodes):
            n.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--peers", action="store_true", help="Also test three temporary local QUIC peers")
    parser.add_argument("--meter", action="store_true", help="With --peers, check the real rolling minute across a crash")
    args = parser.parse_args()
    if args.meter and not args.peers:
        parser.error("--meter requires --peers")
    with tempfile.TemporaryDirectory(prefix="kr-share-") as scratch:
        node = Node(Path(scratch).resolve(), args.binary.resolve(strict=True), "local", mode="offline")
        try:
            exercise(node)
        finally:
            node.stop()
    if args.peers:
        with tempfile.TemporaryDirectory(prefix="kr-peer-share-") as scratch:
            transfer(Path(scratch).resolve(), args.binary.resolve(strict=True), meter=args.meter)


if __name__ == "__main__":
    main()
