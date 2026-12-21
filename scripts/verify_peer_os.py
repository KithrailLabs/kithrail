#!/usr/bin/env python3
"""Check native to x86 Linux QUIC, recovery and encrypted file replication.
Use only trusted local builds. This boots a trusted test node with no network
adapter. The fixture transports opaque datagrams between two pinned loopback
ports and provides a separate test control channel. With --workflow only the
native node runs local inference and launches disposable task VMs.
"""
import argparse
import json
from pathlib import Path
import queue
import select
import shutil
import socket
import stat
import struct
import subprocess
import tempfile
import threading
import time

from build_guest import Cpio, SUMS, VERSION, sha
from soak import Node, full_history

LOCAL = "127.0.0.1"
MAX = 4*1024**2


def check(value, message):
    if not value:
        raise ValueError(message)


def read_binary(path):
    raw = path.read_bytes()
    check(raw[0:6] == b"\x7fELF\x02\x01" and raw[18:20] == b"\x3e\0", "Expected x86-64 Linux ELF")
    return raw


def launch(args, tmp, host_port, linux_port, *, prepare=None):
    """Retry once only when emulated x86 hangs calibrating its early clock."""
    proc = boot(args, tmp, host_port, linux_port, prepare=prepare)
    try:
        # Wait without consuming the first bridge frame. Never replay an
        # exercise that could have started, or a failure after userspace.
        ready, _, _ = select.select([proc.stdout], [], [], 25)
        log = tmp / "console.log"
        if ready or proc.poll() is not None or not log.is_file():
            return proc
        with log.open("rb") as stream:
            console = stream.read(65537)
        if (len(console) > 65536 or b"Unable to calibrate against PIT" not in console
                or not console.rstrip().endswith(b"tsc: Marking TSC unstable due to could not calculate TSC khz")):
            return proc
    except BaseException:
        proc.kill()
        proc.communicate()
        raise
    proc.kill()
    proc.communicate()
    print("Retrying an emulated kernel clock stall before the peer started", flush=True)
    return boot(args, tmp, host_port, linux_port, prepare=prepare)


def boot(args, tmp, host_port, linux_port, *, prepare=None):
    manifest = json.loads((args.image/"image.json").read_text())
    # QEMU microvm expects a bzImage. The appliance also supplies a
    # decompressed kernel for the Firecracker host.
    iso=args.cache/f"alpine-virt-{VERSION}-x86_64.iso"
    check(sha(iso.read_bytes())==SUMS["x86_64"][0],"Kernel source digest mismatch")
    kernel=tmp/"vmlinuz"
    kernel.write_bytes(subprocess.check_output([shutil.which("bsdtar") or "tar","-xOf",iso,"boot/vmlinuz-virt"]))
    initrd = (args.image/"initramfs.gz").read_bytes()
    check(manifest["arch"] == "x86_64" and sha((args.image/"kernel").read_bytes()) == manifest["kernel_sha256"]
          and sha(initrd) == manifest["initrd_sha256"], "Verify the supplied base image")
    overlay = Cpio()
    mode = stat.S_IFREG | 0o755
    overlay.write("sbin/kithraild", read_binary(args.linux), mode)
    overlay.write("sbin/peer-bridge", read_binary(args.bridge), mode)
    overlay.write("test-init", Path(__file__).with_name("guest-peer-init.sh").read_bytes(), mode)
    overlay.write(".test-peer", f"{host_port} {linux_port} {int(time.time())+args.skew}".encode())
    if prepare is not None:
        prepare(overlay, manifest, initrd)
    (tmp/"boot.gz").write_bytes(initrd+overlay.finish())
    return subprocess.Popen([
        shutil.which("qemu-system-x86_64") or "qemu-system-x86_64", "-machine",
        "microvm,acpi=on,auto-kernel-cmdline=on", "-accel", "tcg", "-cpu", "max", "-smp", "2",
        "-m", "1024", "-no-reboot", "-display", "none", "-nodefaults", "-nic", "none",
        "-monitor", "none", "-serial", "file:console.log", "-kernel", kernel,
        "-initrd", tmp/"boot.gz", "-append",
        "console=ttyS0 earlycon=uart,io,0x3f8,115200 loglevel=7 panic=1 random.trust_cpu=on pci=off rdinit=/test-init",
        "-chardev", "stdio,id=peer,signal=off", "-device", "virtio-serial-device",
        "-device", "virtserialport,chardev=peer,name=test-peer,nr=1"],
        cwd=tmp, env={"HOME": str(tmp), "PATH": "/usr/bin:/bin"},
        stdin=subprocess.PIPE, stdout=subprocess.PIPE)


class Linux:
    def __init__(self, proc, channel, host_port):
        self.proc, self.channel = proc, channel
        self.host = (LOCAL,host_port)
        self.lock = threading.Lock()
        self.frames = queue.Queue()
        self.done = threading.Event()
        self.partitioned = threading.Event()
        self.received = self.sent = self.dropped = 0
        # With no host socket, only the control console is connected. Any
        # guest peer traffic is discarded without opening a UDP endpoint.
        workers = (self.read,) if channel is None else (self.read, self.forward)
        self.threads = [threading.Thread(target=fn,daemon=True) for fn in workers]
        for th in self.threads:
            th.start()

    def close(self):
        self.done.set()
        if self.proc.poll() is None:
            # This VM owns only a temporary memory volume.
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
        for th in self.threads:
            th.join(timeout=2)
        try:
            self.proc.stdin.close()
        except BrokenPipeError:
            # The emulator has been reaped. A final datagram still buffered
            # by the writer has no receiver. Live requests must still fail.
            pass
        finally:
            self.proc.stdout.close()

    def send(self, tag, payload=b""):
        check(len(payload)<MAX,"Oversized test frame")
        with self.lock:
            self.proc.stdin.write(struct.pack("!I", len(payload)+1)+tag+payload)
            self.proc.stdin.flush()

    def read(self):
        try:
            while not self.done.is_set():
                length, = struct.unpack("!I", self.proc.stdout.read(4))
                check(1<=length<=MAX,"Invalid fixture reply size")
                data = self.proc.stdout.read(length)
                check(len(data)==length, "Incomplete guest response")
                if data[:1] != b"U":
                    self.frames.put(data)
                elif self.channel is None or self.partitioned.is_set():
                    self.dropped += 1
                else:
                    check(length <= 65508,"Invalid datagram")
                    self.channel.sendto(data[1:], self.host)
                    self.received += 1
        except Exception as error:
            self.frames.put(error)

    def forward(self):
        try:
            while not self.done.is_set():
                try:
                    data, source = self.channel.recvfrom(65536)
                except socket.timeout:
                    continue
                if self.done.is_set():
                    return
                if source != self.host:
                    continue
                if self.partitioned.is_set():
                    self.dropped += 1
                else:
                    self.send(b"U",data)
                    self.sent += 1
        except Exception as error:
            self.frames.put(error)

    def receive(self, tag):
        raw = self.frames.get(timeout=180)
        if isinstance(raw, Exception):
            raise raw
        if raw[:1] == b"E":
            raise RuntimeError(raw[1:].decode())
        check(raw[:1] == tag, "Unexpected reply from peer fixture")
        return raw[1:]

    def rpc(self, op, **values):
        self.send(b"C", json.dumps(dict(op=op,**values),separators=(",",":")).encode())
        reply=json.loads(self.receive(b"C"))
        if "error" in reply:
            raise RuntimeError(reply["error"])
        return reply["result"]


def confirm(node, project=None):
    s = node.rpc("status",**({"project":project} if project else {}))
    check(s["loopback_only"] and s["network"] and s["custom_network"]
          and not s["accounts"] and not s["contribution"]["enabled"],"Unexpected node permissions")
    return s


def goal_progress(state, phase=None):
    view = state["view"]
    objective, = view["objectives"]
    check(view.get("goals") == {objective: {"persistent": True}}, "Lost or changed the signed goal")
    status = state["goal_status"][objective]
    if phase is not None:
        check(status["phase"] == phase and status["tasks"] == 1
              and status["completed"] == int(phase == "Completed"),
              f"Unexpected objective progress {status}")
    return status


def shared_code(linux, project):
    state = confirm(linux, project)
    goal_progress(state)
    check(state["shared_sources"] and not state["enrolled"] and not state["bindings"]
          and not state["jobs"] and len(state["projects"]) == 1, "Unexpected contributor access")
    result = linux.rpc("symbols", project=project, spec=state["spec_hash"], query="can_board")
    entries = [item["excerpt"] for item in result["items"]
               if item["definition"]["path"] == "demo/boarding.py" and "def can_board" in item["excerpt"]]
    check(len(entries) == 1, "Linux did not index the authorized source")
    return entries[0]


def observe_work(host, linux, project, deadline, while_active):
    """Only the native node is enrolled for work. Linux observes the signed results."""
    from team_trial import check_bundle, decision_receipt, validation_digest

    roles = {"qwen3-0.6b-q8": ["classify"], "qwen2.5-coder-1.5b-q4": ["implement"],
             "qwen3-1.7b-q8": ["review", "assist"], "qwen3-4b-q4": ["plan", "review"]}
    inventory = json.loads(subprocess.check_output(host.command + ["doctor", "--verify"],
                                                   cwd=host.path.parent, timeout=240))
    available = {m["name"] for m in inventory["models"] if m["state"] == "verified"}
    check(set(roles) <= available and inventory["vm_helper"] and inventory["model_worker"]
          and inventory["image_present"] and inventory["host_present"] and inventory["sandbox"],
          "The native workflow needs an offline team package with the VM and four verified models")
    original = shared_code(linux, project)
    host.rpc("pause", project=project, paused=True)
    state = confirm(host, project)
    check("decision_limits" in state and "decision_limits" in confirm(linux, project),
          "Workflow requires linked decisions on both devices")
    base = state["view"]["spec"]["repos"][0]["revision"]
    limits = state["resource_limits"]
    limits["guest"]["memory_mib"] = 512
    settings = state["contribution"]
    settings.update(enabled=True, slots=1)
    started = time.monotonic()
    end = started + deadline

    def until(node, phase, ready):
        last = None
        while time.monotonic() < end:
            current = node.rpc("status", project=project)
            if node is linux:
                check(not current["contribution"]["enabled"] and not current["bindings"]
                      and not current["enrolled"] and not current["jobs"]
                      and len(current["projects"]) == 1, "Unexpected Linux work")
            check(not current["accounts"], "Billing account present")
            progress = (phase, list(current["states"].values()), list(current["gates"].values()),
                        current["blocked"])
            if progress != last:
                print(json.dumps(progress), flush=True)
                last = progress
            if ready(current):
                return current
            time.sleep(2)
        raise RuntimeError(f"Timed out waiting for {phase} {last}")

    def approved(s):
        return [key for key, gate in s["gates"].items() if gate == "approved"
                and not s["pending_evidence"].get(key)]

    try:
        host.rpc("contribute", settings=settings, limits=limits, expected=state["limits_hash"])
        host.rpc("setup_team", project=project, while_active=while_active, validation=True, roots={},
                 approved_spec=state["spec_hash"],
                 team=[dict(model=k, skills=v, gpu=False) for k, v in roles.items()])
        until(linux, "pause", lambda s: s["view"]["paused"])
        host.rpc("pause", project=project, paused=False)
        until(linux, "assigned", lambda s: s["states"] and not s["view"]["paused"])
        linux.partitioned.set()
        state = until(host, "native work", approved)
        candidate, = approved(state)
        check(not approved(confirm(linux, project)), "Partition was ineffective")
        linux.send(b"B")
        check(linux.receive(b"R") == b"restarted", "Linux restart failed")
        check(shared_code(linux, project) == original, "Restart lost the offline source")
    finally:
        host.rpc("stop_local")
        linux.partitioned.clear()

    remote = until(linux, "catch-up", lambda s: candidate in approved(s) and s["shared_sources"])
    check(goal_progress(state, "Awaiting integration") == goal_progress(remote, "Awaiting integration"),
          "Native and Linux peers reported different proposal status")
    audit = []
    for node, view in [(host, state["view"]), (linux, remote["view"])]:
        change = view["candidates"][candidate]
        check(change["validator"] == host.device["id"] and not change["published"]
              and not change["adopted"], "Wrong authority or unexpected publication")
        proof = validation_digest(node, project, candidate, change, report_version=2)
        patch = node.rpc("patch", project=project, candidate=candidate, repo="demo")
        check(patch["revision"] == base and patch["artifact"] == change["artifact"]
              and "can_board" in patch["patch"] and "check_boarding.py" not in patch["patch"],
              "Invalid patch preview")
        audit.append((proof, patch))
    check(audit[0] == audit[1], "Peers saw different checks or patch contents")
    bundle = host.path.parent / "example.bundle"
    host.rpc("finish_example", project=project, candidate=candidate, output=str(bundle))
    revision = confirm(host, project)["view"]["spec"]["repos"][0]["revision"]
    check_bundle(host.path.parent, bundle, revision, base)
    remote = until(linux, "adoption", lambda s: s["gates"].get(candidate) == "adopted"
                   and list(s["states"].values()) == ["completed"] and s["shared_sources"]
                   and s["view"]["spec"]["repos"][0]["revision"] == revision
                   and decision_receipt(s, candidate))
    decisions = decision_receipt(remote, candidate)
    accepted = confirm(host, project)
    check(goal_progress(accepted, "Completed") == goal_progress(remote, "Completed"),
          "Native and Linux peers disagreed on completion")
    check(decisions == decision_receipt(accepted, candidate),
          "Different decision records on the native and Linux peers")
    updated = shared_code(linux, project)
    check(revision != base and updated != original and "doors_open" in updated
          and "seats_free" in updated, "Source search did not advance with adoption")
    original_patch = linux.rpc("patch", project=project, candidate=candidate, repo="demo")
    check(original_patch["historical"] and original_patch["patch"] == audit[0][1]["patch"]
          and original_patch["revision"] == base and original_patch["gate"] == "adopted",
          "The historical patch no longer matches the verified change")
    change = remote["view"]["candidates"][candidate]
    check(audit[0][0] == validation_digest(linux, project, candidate, change, report_version=2),
          "Evidence changed after adoption")
    print(json.dumps(dict(workflow="passed", goal="completed", revision=revision, proof=audit[0][0], decision_sha256=decisions,
                          seconds=round(time.monotonic()-started), linux_executions=0)), flush=True)
    return candidate


def exercise(host, linux, rounds, skew, workflow, deadline, while_active=False):
    check(linux.receive(b"R") == b"ready", "Linux node did not become ready")
    first=confirm(linux)
    device=first["device"]
    # This isolated profile is on a 192 MiB tmpfs. The production 2 GiB
    # free-space floor would (correctly) refuse every object on this fixture.
    limits=first["resource_limits"]
    limits["max_cache_mib"]=16
    limits["guest"]["min_free_mib"]=32
    linux.rpc("contribute", settings=first["contribution"], limits=limits, expected=first["limits_hash"])
    check(confirm(linux)["cache_disk_allowance"] >= 1048576,"Test disk is full")
    check(confirm(host)["device"]["id"] != device["id"], "Duplicate identities")
    print("Independent native and Linux profiles ready",flush=True)
    project = host.rpc("create_example")["project"]
    host.rpc("create",spec=dict(version=1,name="Hidden",vision="Stay private"))
    package = host.rpc("invite",project=project,
                       grant=dict(device=device,role="contributor",trusted=False,expires=0),ttl=1200)
    linux.rpc("join", **package)
    host.rpc("pair",ticket=linux.rpc("ticket",project=project))
    linux.rpc("pair",ticket=host.rpc("ticket",project=project))

    def converge(count):
        end=time.monotonic()+120
        while True:
            a,b=[confirm(n,project) for n in (host,linux)]
            check(len(b["projects"])==1, "Unshared project disclosed")
            if (a["decision_count"] == b["decision_count"] == count and
                a["decision_digest"] == b["decision_digest"] and
                a["view"]["snapshot"] and a["view"]["snapshot"] == b["view"]["snapshot"] and
                a["view"]["goals"] == b["view"].get("goals") and a["goal_status"] == b["goal_status"] and
                a["artifact_bytes"] == b["artifact_bytes"] and b["artifact_bytes"] > 0):
                return b
            if time.monotonic()>end:
                detail=[(n["artifact_bytes"], n["decision_count"], n["links"]) for n in (a,b)]
                raise RuntimeError(f"Peers did not converge. Local and Linux values {detail}")
            time.sleep(.5)

    def note(n, title):
        n.rpc("note", project=project, note=dict(title=title, text="Preserve both inputs",
                                                evidence=[], alternatives=[], links=[]))

    initial = converge(0)
    original = shared_code(linux, project)
    print("Signed example, searchable code and encrypted artifacts agree",flush=True)
    recovery=0
    for i in range(rounds):
        count=i*3
        linux.partitioned.set()
        try:
            note(host, f"Native device {i}")
            note(linux, f"Linux device {i}")
            for n in (host, linux):
                check(confirm(n,project)["decision_count"]==count+1,"Test network did not partition")
            linux.send(b"B")
            check(linux.receive(b"R")==b"restarted", "Missing Linux restart")
            recovered = confirm(linux,project)
            check(device==recovered["device"] and recovered["decision_count"]==count+1,
                  "Lost Linux identity or offline decision")
            host.stop(crash=True)
            host.start()
            check(confirm(host,project)["decision_count"]==count+1, "Lost native decision")
        finally:
            linux.partitioned.clear()
        start=time.monotonic()
        converge(count+2)
        recovery=max(recovery,time.monotonic()-start)
        note(linux if i%2==0 else host, f"Reconnected {i}")
        final=converge(count+3)
        check(initial["artifact_bytes"]==final["artifact_bytes"], "Unexpected duplicate storage")
        print(json.dumps(dict(round=i+1,decisions=count+3,slowest_recovery=round(recovery,2))),flush=True)
    check(full_history(host,project,rounds*3)==full_history(linux,project,rounds*3),"History digests differ")
    check(linux.sent and linux.received and linux.dropped,"Did not exercise datagram loss")

    check(shared_code(linux, project) == original, "Offline file search changed on restart")
    candidate = observe_work(host, linux, project, deadline, while_active) if workflow else None

    # The receiver had the previous key before it went offline. A new
    # authenticated connection after removal must not unlock later records.
    previous=host.rpc("ticket",project=project)
    linux.partitioned.set()
    try:
        host.rpc("revoke",project=project,device=device["id"])
        note(host,"Private after removal")
    finally:
        linux.partitioned.clear()
    try:
        linux.rpc("pair",ticket=previous)
    except RuntimeError:
        pass
    else:
        raise ValueError("Removed peer reconnected with an obsolete ticket")
    end=time.monotonic()+30
    while True:
        s=confirm(linux)
        check("Private after removal" not in json.dumps(s),"Disclosure after removal")
        if not s["projects"]:
            break
        if time.monotonic()>end:
            raise RuntimeError("Signed removal did not reach Linux")
        time.sleep(.5)
    rejected = [("symbols", dict(query="can_board")), ("decisions", dict(before=None))]
    if candidate:
        rejected.append(("patch", dict(candidate=candidate, repo="demo")))
    for op, values in rejected:
        try:
            linux.rpc(op, project=project, **values)
        except RuntimeError:
            pass
        else:
            raise ValueError(f"Removed peer still has {op} access")
    confirm(linux)
    print(json.dumps(dict(result="passed",decisions=rounds*3, encrypted_bytes=initial["artifact_bytes"],
                          restarts=rounds*2, clock_offset=skew, revoked=True,
                          sent=linux.sent,received=linux.received,dropped=linux.dropped)),flush=True)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ["native","linux","image","bridge","cache"]:
        parser.add_argument("--"+name, type=lambda p:Path(p).resolve(strict=True),required=True)
    parser.add_argument("--rounds",type=int,default=1,help="Partition, lose both daemons and converge repeatedly")
    parser.add_argument("--skew",type=int,default=0,help="Offset the disposable Linux clock in seconds")
    parser.add_argument("--workflow",action="store_true",help="Run the local model team on the native node")
    from verify_install import add_activity_option
    add_activity_option(parser)
    parser.add_argument("--deadline",type=int,help="Workflow timeout in seconds including idle time")
    args=parser.parse_args()
    if args.while_active and not args.workflow:
        parser.error("--while-active applies only to --workflow")
    if args.deadline is None:
        args.deadline = 1800 if args.while_active else 2400
    if args.deadline <= 0:
        parser.error("Use a positive workflow deadline")
    if not (1<=args.rounds<=1000 and -120<=args.skew<=120):
        parser.error("Use 1–1000 rounds and a guest offset within two minutes")
    with tempfile.TemporaryDirectory(prefix="kr-peer-os-") as folder, socket.socket(type=socket.SOCK_DGRAM) as sock:
        tmp=Path(folder).resolve()
        sock.settimeout(.5)
        sock.bind((LOCAL,0))
        linux_port=sock.getsockname()[1]
        with socket.socket(type=socket.SOCK_DGRAM) as reservation:
            reservation.bind((LOCAL,0))
            host_port=reservation.getsockname()[1]
        host=Node(tmp,args.native,"host",loopback=True,port=host_port)
        try:
            proc=launch(args,tmp,host_port,linux_port)
            linux=Linux(proc,sock,host_port)
            try:
                exercise(host,linux,args.rounds,args.skew,args.workflow,args.deadline,args.while_active)
            finally:
                linux.close()
        except BaseException:
            log=tmp/"console.log"
            if log.exists():
                print(log.read_bytes()[-2048:].decode(errors="replace"))
            raise
        finally:
            host.stop()


if __name__=="__main__":
    main()
