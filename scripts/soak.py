"""Exercise isolated temporary Kithrail installations. No providers or publishers.

Use a short duration for development or a week for local stress testing.
Qualify a physical network separately with fleet_soak.py.
The digest check uses signed projections, excluding local operational counters.
"""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time


@contextmanager
def private_home(directory):
    """One disposable, single-threaded CLI driver and its child processes."""
    root = Path(directory).resolve(strict=True)
    info = root.stat()
    if os.name != "posix" or not root.is_dir() or info.st_uid != os.geteuid() or info.st_mode & 0o077:
        raise ValueError("Use an owner-only temporary directory")
    original = os.environ.copy()
    original_temp = tempfile.tempdir
    try:
        # No user-selected provider, developer tool, proxy, Git, account,
        # wallet or host profile settings should reach the test daemons.
        os.environ.clear()
        os.environ.update(HOME=str(root), CFFIXED_USER_HOME=str(root), TMPDIR=str(root),
                          PATH="/usr/bin:/bin:/usr/sbin:/sbin", GIT_CONFIG_NOSYSTEM="1",
                          GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0",
                          XDG_CACHE_HOME=str(root/"cache"), XDG_CONFIG_HOME=str(root/"config"),
                          XDG_DATA_HOME=str(root/"data"))
        tempfile.tempdir = str(root)
        yield root
    finally:
        tempfile.tempdir = original_temp
        os.environ.clear()
        os.environ.update(original)


class Control:
    def __init__(self, path):
        self.path = path

    def rpc(self, op, **values):
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(60)
            sock.connect(str(self.path / "control.sock"))
            data = json.dumps(dict(op=op, **values), separators=(",", ":")).encode()
            sock.sendall(struct.pack("!I", len(data)) + data)
            with sock.makefile("rb") as reader:
                length, = struct.unpack("!I", reader.read(4))
                if length > 16 * 1024 * 1024:
                    raise ValueError("oversized response")
                result = json.loads(reader.read(length))
                if "error" in result:
                    raise RuntimeError(result["error"])
                return result["result"]


def valid_peer_port(mode, port):
    return mode in ("owner", "peer") and type(port) is int and 1024 <= port <= 65535


class Node(Control):
    def __init__(self, root, binary, name, *, mode, port=0, peer_port=None):
        # A new local rehearsal must never join the regular peer network
        # simply because its author omitted a flag.
        if mode not in ("offline", "local", "owner", "peer") or (port and mode != "local"):
            raise ValueError("Unknown test network mode or port outside loopback")
        if peer_port is not None and not valid_peer_port(mode, peer_port):
            raise ValueError("A fixed peer port needs owner or peer mode and a port from 1024 to 65535")
        self.mode = mode
        self.port = port
        self.peer_port = peer_port
        self.path = root / name
        self.key = root / (name + ".seed")
        self.command = [binary, "--home", self.path, "--key-file", self.key]
        self.proc = None
        # A newly installed app can take longer to open for the first time
        # than an enrolled peer takes to restart. Match the desktop's first
        # open limit, without relaxing any restart or convergence deadline.
        started = time.monotonic()
        try:
            identity = subprocess.check_output(self.command + ["init"], cwd=root, timeout=90)
        except subprocess.TimeoutExpired as error:
            raise RuntimeError("Initial device setup did not finish in 90 seconds") from error
        self.device = json.loads(identity)
        elapsed = time.monotonic() - started
        if elapsed >= 20:
            print(f"Slow initial device setup took {elapsed:.1f} seconds", file=sys.stderr, flush=True)
        try:
            self.start()
        except BaseException:
            self.stop(crash=True)
            raise

    def start(self):
        args = ["serve", "--offline"] if self.mode == "offline" else ["serve"]
        if self.mode == "local":
            args.extend(["--loopback", "--port", str(self.port)])
        elif self.peer_port is not None:
            args.extend(["--port", str(self.peer_port)])
        self.proc = subprocess.Popen(self.command + args, cwd=self.path,
                                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        until = time.monotonic() + 30
        while time.monotonic() < until:
            if self.proc.poll() is not None:
                raise RuntimeError(f"{self.path.name} did not start")
            try:
                if self.rpc("identity") == self.device:
                    snapshot = self.rpc("status")
                    if (snapshot.get("network") is not (self.mode != "offline")
                            or snapshot.get("loopback_only") is not (self.mode == "local")
                            or (self.peer_port is not None and snapshot.get("custom_network") is not True)):
                        self.stop(crash=True)
                        raise RuntimeError("The test daemon has the wrong network mode")
                    return
            except OSError:
                pass
            time.sleep(0.1)
        self.stop(crash=True)
        raise RuntimeError("node startup timed out")

    def stop(self, crash=False):
        if self.proc is None:
            return
        if self.proc.poll() is None:
            if crash:
                self.proc.kill()
            else:
                self.proc.terminate()
            try:
                self.proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        self.proc = None



def converge(nodes, project, count, deadline=60, *, sample=None):
    start = time.monotonic()
    while time.monotonic() - start < deadline:
        states = [n.rpc("status", project=project) for n in nodes]
        if any(s["accounts"] or s["bindings"] or s["contribution"]["enabled"] for s in states):
            raise RuntimeError("unrequested computation or financial exposure")
        views = [s["view"] for s in states]
        # Each node sees only its own private correspondence.
        for view in views:
            if view:
                view["messages"] = [m for m in view["messages"] if not isinstance(m["channel"], dict) or "direct" not in m["channel"]]
        if all(v and v["spec"]["version"] == 1 and s.get("decision_count",len(v["knowledge"]))==count for v,s in zip(views,states)):
            if all(v == views[0] for v in views[1:]) and len({s.get("decision_digest") for s in states})==1:
                if views[0]["conflicts"]:
                    raise RuntimeError("unexpected conflicts")
                if sample is not None:
                    sample(states)
                return time.monotonic() - start
        time.sleep(0.4)
    raise RuntimeError(f"convergence timed out, notes per node: {[len(s['view']['knowledge']) for s in states]}")


def full_history(peer,project,count,inspect=None):
    # Read each page separately. Compare the actual ordered decision objects
    # in addition to the digest of the set of signed IDs.
    current=peer.rpc("status",project=project)
    records=[]
    while True:
        page=peer.rpc("decisions",project=project,before=records[-1][0] if records else None)
        records.extend(page["items"])
        if not page["more"]:break
        if not page["items"] or len(records)>=count:raise RuntimeError("Broken memory cursor")
    if not (len(records)==len({item[0] for item in records})==count==current["decision_count"]):
        raise RuntimeError("Decision count, unique IDs or page contents differ")
    if inspect is not None:
        inspect(records)
    digest=hashlib.sha256(json.dumps(records,sort_keys=True).encode()).hexdigest()
    return current["decision_digest"],digest


def run(args, root, nodes, *, recorder=None):
    if not __debug__:
        raise RuntimeError("Run the reliability checks without Python optimization")
    binary = root / "kithraild"
    shutil.copy2(args.binary, binary)
    for name in ["owner", "reviewer", "worker"]:
        nodes.append(Node(root, binary, name, mode="local"))
    owner = nodes[0]
    spec = {"version": 1, "name": "Reliability test", "vision": "Test event delivery"}
    project = owner.rpc("create", spec=spec)["project"]
    hidden=owner.rpc("create", spec=dict(spec, name="Not shared"))["project"]
    for n in nodes[1:]:
        package = owner.rpc("invite", project=project, grant=dict(device=n.device, role="contributor", trusted=False, expires=0), ttl=3600)
        n.rpc("join", **package)
    for n in nodes[1:]:
        n.rpc("pair", ticket=owner.rpc("ticket", project=project))
    for n in nodes:
        for other in nodes:
            if n is not other:
                n.rpc("pair", ticket=other.rpc("ticket", project=project))
    converge(nodes, project, 0)
    for n in nodes[1:]:
        if len(n.rpc("status")["projects"]) != 1:
            raise ValueError("unrelated project disclosure")
    owner.rpc("message", project=project, channel={"direct": nodes[1].device["id"]}, text="only two participants")
    nodes[1].rpc("pair", ticket=owner.rpc("ticket", project=project))
    nodes[2].rpc("pair", ticket=owner.rpc("ticket", project=project))
    assert nodes[1].rpc("status", project=project)["view"]["messages"][-1]["text"] == "only two participants"
    assert not nodes[2].rpc("status", project=project)["view"]["messages"]
    # A project-specific hold must survive an owner-wide pause/resume.
    owner.rpc("pause",project=hidden,paused=True)
    audience=owner.rpc("audience")
    assert {p["id"] for p in audience["projects"]}=={project,hidden}
    owner.rpc("announce",expected=audience["expected"],text="Scheduled maintenance")
    owner.rpc("pause",project=None,paused=True)
    converge(nodes,project,0)
    for n in nodes[1:]:
        current=n.rpc("status",project=project)
        assert current["view"]["organization_paused"] and current["view"]["paused"]
        assert len(current["projects"])==1 and hidden not in json.dumps(current["view"])
        assert [m["text"] for m in current["view"]["messages"] if m.get("announcement")]==["Scheduled maintenance"]
    owner.rpc("pause",project=None,paused=False)
    converge(nodes,project,0)
    assert all(not n.rpc("status",project=project)["view"]["paused"] for n in nodes)
    assert owner.rpc("status",project=hidden)["view"]["paused"]
    start = time.monotonic()
    count = disruptions = 0
    max_recovery = 0
    budget = args.max_mib * 1048576
    baseline = size = sum(p.stat().st_size for p in root.rglob("*") if p.is_file() and p != binary)
    if recorder:
        recorder.begin(binary, nodes, start, baseline)
    stopped = False
    while time.monotonic() - start < args.seconds:
        if args.stop_file and args.stop_file.exists() and count > 0:
            stopped = True
            break
        began = time.monotonic()
        interrupted = nodes[disruptions % 3] if count % args.disrupt_every == 0 else None
        crash = disruptions % 2 == 0
        if interrupted:
            interrupted.stop(crash=crash)
            disruptions += 1
        writer = next(n for n in nodes[count % 3:] + nodes[:count % 3] if n is not interrupted)
        count += 1
        note = dict(title=f"Durable note {count}", text="Control " + secrets.token_hex(32),
                    evidence=[], alternatives=[], links=[])
        writer.rpc("note", project=project, note=note)
        if interrupted:
            if disruptions % 3 == 0:
                # An organization can lose every live socket. Rely solely on the
                # saved contact books, port preferences and durable history.
                for peer in nodes:
                    peer.stop(crash=True)
                for peer in nodes:
                    peer.start()
            else:
                interrupted.start()
        wait = converge(nodes, project, count, sample=recorder.observe if recorder else None)
        max_recovery = max(max_recovery, wait)
        size = sum(p.stat().st_size for p in root.rglob("*") if p.is_file() and p != binary)
        if size > budget:
            raise RuntimeError("disk growth exceeded test ceiling")
        if recorder:
            recorder.step(began, nodes.index(writer), nodes.index(interrupted) if interrupted else None,
                          bool(interrupted and crash), bool(interrupted and disruptions % 3 == 0),
                          note, wait, size)
        if count % 25 == 0 or interrupted:
            print(json.dumps(dict(elapsed=round(time.monotonic()-start,2),notes=count,disruptions=disruptions,
                                  recovery_seconds=round(wait,2),bytes=size)), flush=True)
        time.sleep(max(0, min(args.interval, args.seconds - (time.monotonic() - start))))
    # An encrypted checkpoint must open on an empty installation with the same
    # device seed and reproduce the authorized state byte-for-byte.
    ended=time.monotonic()
    inspect=recorder.history if recorder else None
    reference=full_history(owner,project,count,inspect)
    for peer in nodes[1:]:
        assert full_history(peer,project,count,inspect)==reference
    snapshot = root / "backup"
    owner.rpc("backup", path=str(snapshot))
    if recorder:
        recorder.reject_wrong_owner(binary, root, snapshot, nodes[1].key)
    restore = root / "restore"
    cmd = [binary, "--home", restore, "--key-file", owner.key]
    info = json.loads(subprocess.check_output(cmd + ["restore", snapshot], timeout=180, cwd=root))
    assert info["device"] == owner.device["id"] and project in info["projects"]
    assert b"Durable note" not in snapshot.read_bytes()
    digest = hashlib.sha256(json.dumps(owner.rpc("status", project=project)["view"], sort_keys=True).encode()).hexdigest()
    restored = subprocess.Popen(cmd + ["serve", "--offline"], cwd=root)
    try:
        for _ in range(200):
            if (restore / "control.sock").exists():
                break
            time.sleep(0.1)
        view = json.loads(subprocess.check_output(cmd + ["status", "--project", project], timeout=60))["view"]
        assert hashlib.sha256(json.dumps(view, sort_keys=True).encode()).hexdigest() == digest
        assert full_history(Control(restore),project,count,inspect)==reference
        held=Control(restore).rpc("status",project=hidden)["view"]
        assert held["project_paused"] and held["paused"] and not held["organization_paused"]
    finally:
        restored.terminate()
        restored.wait(timeout=20)
    if recorder:
        restored_size=sum(p.stat().st_size for p in root.rglob("*") if p.is_file() and p != binary)
        recorder.finish(stopped, ended, reference, digest, restored_size, snapshot.stat().st_size)
        return
    print(json.dumps(dict(result="stopped" if stopped else "passed",seconds=round(time.monotonic()-start,2),notes=count,
        disruptions=disruptions,peak_recovery_seconds=round(max_recovery,2),bytes=size,
        growth_bytes=size-baseline,restored=True,projection=digest,decisions=reference[1])), flush=True)


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",type=Path,required=True)
    parser.add_argument("--seconds",type=float,default=7*86400)
    parser.add_argument("--interval",type=float,default=60)
    parser.add_argument("--disrupt-every",type=int,default=30)
    parser.add_argument("--max-mib",type=int,default=1024)
    parser.add_argument("--stop-file",type=Path)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="kr-soak-") as name, private_home(name) as root:
        nodes=[]
        try:
            run(args,root,nodes)
        finally:
            for node in nodes:
                node.stop()
