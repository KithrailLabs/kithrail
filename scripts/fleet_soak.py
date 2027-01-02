#!/usr/bin/env python3
"""Exercise a disposable Kithrail organization on 3–8 trusted computers.

Each computer runs this script independently. Only public device cards and
sealed invitations cross the manual setup channel. From the first handshake
onwards, participants use the regular authenticated peer network. No shared
drive, project checkout, authority over a real node or SSH access is needed.
"""
import argparse
import base64
from collections import Counter
import concurrent.futures
import contextlib
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

from soak import Control, Node, full_history, valid_peer_port

NAME = "Kithrail network endurance test"
INVITATION_SECONDS = 3600
MIB = 1024 * 1024
_output_lock = threading.Lock()


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def valid_release(version):
    return (isinstance(version, str) and 0 < len(version) <= 64 and
            re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", version)
            is not None)


def executable_digest(binary):
    """Hash the test daemon without storing its path or reading a user profile."""
    require(binary.is_file() and not binary.is_symlink(), "Use a regular daemon executable")
    value = hashlib.sha256()
    with binary.open("rb") as file:
        before = os.fstat(file.fileno())
        require(before.st_size > 0, "Missing daemon content")
        while chunk := file.read(MIB):
            value.update(chunk)
    after = binary.stat()
    require(os.path.samestat(before, after) and before.st_size == after.st_size
            and before.st_mtime_ns == after.st_mtime_ns, "Daemon changed during verification")
    return value.hexdigest()


def builds_digest(rows):
    """Bind the advertised platform and binary to each role, in membership order."""
    values = []
    for device, row in rows:
        version, binary = row.get("release"), row.get("daemon_sha256")
        require(valid_release(version) and isinstance(binary, str)
                and re.fullmatch("[0-9a-f]{64}", binary), "Invalid or missing daemon identification")
        require(all(isinstance(row.get(k), str) and 0 < len(row[k]) <= 64
                    and row[k].isprintable() and row[k].strip() for k in ("system", "arch")),
                "Invalid participant platform")
        values.append([device, row["system"], row["arch"], version, binary])
    return hashlib.sha256(encode(values).encode()).hexdigest()


def sync_sample(snapshot, project):
    """Only counts and durations. Never log addresses, errors or decision contents."""
    links = [l for l in snapshot["links"].values() if l["project"] == project]
    starts = [l["pulling_since"] for l in links if l.get("pulling_since") is not None]
    return dict(contacts=len(links), pulling=len(starts),
                reconnects=sum(l.get("reconnects", 0) for l in links),
                busy_seconds=max([0] + [snapshot["time"] - start for start in starts]),
                longest_last_ms=max([0] + [l.get("last_pull_ms") or 0 for l in links]),
                failed=sum(l.get("error") is not None for l in links))


# Only fixed phase names and gate categories may enter a timeout report.
WAIT_PHASES = {
    "signed membership", "hello", "paired", "all test decisions", "recovered", "confirmed",
    "all three decision histories", "next invitation", "verified", "released", "done", "next",
    "team roster", "ready", "active project", "preceding team member", "safe VM capacity",
    "finished baseline", "baseline-0", "baseline-1", "baseline-2", "approved proposal and evidence",
    "evidence", "reconciled completion", "local stop",
}
WAIT_GATES = {
    "Contributions paused": "disabled", "Waiting for inactivity": "idle_wait",
    "CPU limit": "cpu", "Waiting for CPU load to settle": "cpu_wait",
    "GPU limit": "gpu", "Waiting for GPU load to settle": "gpu_wait",
    "Memory pressure": "memory", "Waiting for memory to settle": "memory_wait",
    "Thermal pressure": "thermal", "Waiting for a fresh temperature reading": "thermal_wait",
    "Waiting for a fresh system reading": "wait", "Waiting for a power reading": "wait",
    "AC power required": "wait", "Outside contribution hours": "wait",
    "Daily electricity allowance exhausted": "wait",
    "Check the date. An electricity reservation is ahead of the clock": "wait",
}


def wait_gate(snapshot, *, guest=False):
    contribution = snapshot.get("contribution")
    enabled = contribution.get("enabled") if isinstance(contribution, dict) else None
    if enabled is False:
        return "disabled"
    if enabled is not True or "blocked" not in snapshot:
        return "unknown"
    reason = snapshot["blocked"]
    # The VM probe can be cooling down while a local model reports idle wait.
    if guest and reason in (None, "Waiting for inactivity"):
        hold = snapshot.get("automatic_guest_blocked")
        if hold not in (None, "Waiting for inactivity"):
            reason = hold
    if reason is None:
        return "ungated" if isinstance(snapshot.get("jobs"), list) else "unknown"
    return WAIT_GATES.get(reason, "unknown") if isinstance(reason, str) else "unknown"


class PhaseTimeout(RuntimeError):
    """A participant exhausted a phase deadline in Trial.until."""


class PhaseSamples:
    """Attribute each interval to the last observed state, including the tail.

    Jobs can overlap a gate. Ungated means no reported local resource hold,
    with no claim that a particular task was runnable or made progress.
    """
    def __init__(self):
        self.counts, self.dwell = Counter(), Counter()
        self.last = None
        self.busy = False
        self.job_samples = self.job_ms = 0
        self.at = self.unobserved = self.span = self.longest = 0

    def advance(self, elapsed_ms):
        delta = elapsed_ms - self.at
        self.at = elapsed_ms
        if self.last is None:
            self.unobserved = elapsed_ms
            return
        self.dwell[self.last] += delta
        if self.busy:
            self.job_ms += delta
        if self.last == "ungated":
            self.span += delta
            self.longest = max(self.longest, self.span)

    def observe(self, snapshot, elapsed_ms, *, guest=False):
        self.advance(elapsed_ms)
        self.last = wait_gate(snapshot, guest=guest)
        self.counts[self.last] += 1
        if self.last != "ungated":
            self.span = 0
        self.busy = isinstance(snapshot.get("jobs"), list) and bool(snapshot["jobs"])
        self.job_samples += int(self.busy)

    def summary(self):
        # The coordinator can read the previous observation while this peer
        # records another. Never share a mutable counter or a status payload.
        return dict(samples=sum(self.counts.values()), last=self.last, counts=dict(self.counts),
                    dwell_ms=dict(self.dwell), unobserved_ms=self.unobserved,
                    job_samples=self.job_samples, job_ms=self.job_ms,
                    longest_ungated_ms=self.longest)


def output(**fields):
    # Rehearsal peers share stdout. A separate newline write lets another
    # peer append its receipt to this one, corrupting an otherwise valid run.
    line = encode(fields) + "\n"
    with _output_lock:
        sys.stdout.write(line)
        sys.stdout.flush()


def card(device):
    """Short enough for the terminal's line input limit. Public keys only."""
    return base64.urlsafe_b64encode(encode(device).encode()).decode()


def parse_card(text):
    require(len(text) <= 768, "Device card exceeds the size limit")
    device = json.loads(base64.b64decode(text, altchars=b"-_", validate=True))
    require(isinstance(device, dict) and set(device) == {"id", "encryption", "endpoint"}
            and all(isinstance(x, str) and re.fullmatch("[a-f0-9]{64}", x)
                    for x in device.values()), "Use a public test device card")
    return device


def open_package(path, expected):
    require(not path.is_symlink() and path.is_file() and path.stat().st_size <= MIB,
            "Expected an ordinary invitation file under 1 MiB")
    with path.open("rb") as file:
        packet = json.loads(file.read(MIB))
    require(isinstance(packet, dict) and set(packet) == {"owner", "invite", "ticket"}
            and packet["owner"] == expected and all(isinstance(v, str) and v for v in packet.values()),
            "Unexpected invitation or owner fingerprint")
    return packet


def options(args):
    # Each operator chooses the duration, traffic and outage schedule locally.
    if hasattr(args, "restart_rounds"):
        return dict(protocol=2, size=args.size, burst=args.initial, restart_rounds=args.restart_rounds,
                    stagger_ms=list(args.stagger_ms), write_ms=args.write_ms, outage_ms=args.outage_ms)
    return dict(protocol=2, size=args.size, seconds=args.seconds, interval=args.interval,
                disrupt_every=args.disrupt_every)


def parse_trial_args(parser):
    parser.add_argument("--loopback", action="store_true",
                        help="Restrict separate owner and peer terminals to this computer")
    parser.add_argument("--peer-port", type=int,
                        help="Fixed local UDP port for a separate computer (1024–65535)")
    args = parser.parse_args()
    if args.peer_port is not None and (args.loopback or not valid_peer_port(args.mode, args.peer_port)):
        parser.error("--peer-port requires owner or peer mode without --loopback and a port from 1024 to 65535")
    return args


def trial_node(root, binary, args):
    mode = "local" if getattr(args, "loopback", False) else args.mode
    return Node(root, binary, "test", mode=mode, peer_port=getattr(args, "peer_port", None))


def create(owner, devices, args):
    members = [owner.device["id"], *[d["id"] for d in devices]]
    require(len(set(members)) == len(members) == args.size, "Expected distinct test devices")
    vision = encode(dict(run=secrets.token_hex(16), members=members, **options(args)))
    spec = dict(version=1, name=NAME, vision=vision, allowed_providers=["local"])
    project = owner.rpc("create", spec=spec)["project"]
    owner.rpc("create", spec=dict(spec, name="Owner only", vision=secrets.token_hex(16)))
    packages = []
    for device in devices:
        grant = dict(device=device, role="contributor", trusted=False, expires=0)
        packages.append(owner.rpc("invite", project=project, grant=grant, ttl=INVITATION_SECONDS))
    return project, packages


def enrollment_window(node):
    """One local wait through the first hello exchange. Only the daemon accepts an invitation."""
    if node.mode == "local":
        return None
    end = time.monotonic() + INVITATION_SECONDS
    cutoff = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + INVITATION_SECONDS))
    output(phase="enrollment", role=node.mode, local_hello_by_utc=cutoff)
    return end


def enroll(node, args, create_project=create):
    if args.mode == "owner":
        print("Owner fingerprint (verify on each peer)", node.device["id"], flush=True)
        cards = []
        for i in range(1, args.size):
            key = parse_card(input(f"Paste public card for peer {i} and press Return\n").strip())
            print(f"Peer {i} fingerprint", key["id"], flush=True)
            cards.append(key)
        end = enrollment_window(node)
        project, packages = create_project(node, cards, args)
        for device, package in zip(cards, packages):
            path = node.path.parent / (device["id"] + ".invite")
            with path.open("x") as out:
                out.write(encode(package))
            print("Transfer only this invitation to the named peer", path, flush=True)
        return project, end
    print("Test device fingerprint", node.device["id"], flush=True)
    print("Send only this public card to the test owner", flush=True)
    print(card(node.device), flush=True)
    path = Path(input("Enter the local path to your sealed invitation\n").strip()).expanduser()
    packet = open_package(path, args.owner_id)
    end = enrollment_window(node)
    return accept(node, packet), end


def accept(node, packet):
    project = node.rpc("join", **packet)["project"]
    # Enrollment installs policy first. Complete the initial authenticated
    # pull before inspecting the project specification.
    node.rpc("pair", ticket=packet["ticket"])
    return project


def safety(snapshot, owner, project):
    require(not snapshot["accounts"] and not snapshot["bindings"] and not snapshot["jobs"]
            and not snapshot["contribution"]["enabled"] and not snapshot.get("enrolled"),
            "Unrequested execution grant, job or financial exposure")
    ids = [p["id"] for p in snapshot["projects"]]
    require(project in ids and len(ids) == (2 if owner else 1), "Project visibility changed")
    view = snapshot["view"]
    require(not view["conflicts"] and view["spec"]["name"] == NAME
            and not view["spec"]["repos"] and not view["spec"]["publish"]
            and not snapshot["policy"]["allow_publish"], "Unexpected scope or conflict")


def writer_digests(records, size, rounds):
    """Verify every slot and compute an ordered commitment for each writer.

    Equal projections alone cannot detect a locally acknowledged note that
    vanished everywhere and was replaced by another writer's duplicate.
    """
    histories = [[None] * rounds for _ in range(size)]
    for _, note in records:
        sample = re.fullmatch(r"Station (0|[1-9][0-9]*) sample (0|[1-9][0-9]*)", note["title"])
        require(sample is not None and re.fullmatch(r"[a-f0-9]{64}", note["text"]),
                "Unexpected trial decision content")
        participant, index = map(int, sample.groups())
        require(participant < size and index < rounds and histories[participant][index] is None,
                "Duplicate or unexpected trial decision")
        histories[participant][index] = note["text"]
    require(all(None not in series for series in histories), "A participant is missing decisions")
    return [hashlib.sha256(encode(series).encode()).hexdigest() for series in histories]


class Trial:
    def __init__(self, node, project, owner, args, stop, *, enrollment_end=None):
        self.node, self.project, self.args = node, project, args
        self.device = node.device["id"]
        self.root = node.path.parent
        self.owner = owner
        self.stop = stop
        self.enrollment_end = enrollment_end
        self.peak = 0
        self.restarts = 0
        self.longest_restart = 0.0
        self.worst_lag = 0
        self.build = None
        self.builds = None
        self.wait_report = None

    def check_daemon(self, state=None):
        # A process can survive replacement of the program on disk. Recheck
        # both the file and the live version around every forced restart.
        binary = executable_digest(self.node.command[0])
        if state is None:
            state = self.state()
        release = state.get("release")
        require(valid_release(release), "The trial requires a daemon that reports its version")
        current = dict(release=release, daemon_sha256=binary)
        require(self.build is None or self.build == current, "Trial daemon changed during the run")
        self.build = current

    def restart(self):
        require(executable_digest(self.node.command[0]) == self.build["daemon_sha256"],
                "Cannot restart with a different trial daemon")
        self.node.start()
        self.check_daemon()

    def state(self):
        require(not self.stop.is_set(), "Trial stopped")
        current = self.node.rpc("status", project=self.project)
        safety(current, self.device == self.owner, self.project)
        require(current["policy"]["owner"] == self.owner, "Owner changed")
        return current

    def size(self):
        # Count logical bytes including SQLite sidecars, backups and restored data.
        used = 0
        for p in self.root.rglob("*"):
            # SQLite may remove a sidecar during the scan.
            with contextlib.suppress(FileNotFoundError):
                if p.name != "kithraild" and p.is_file():
                    used += p.stat().st_size
        self.peak = max(self.peak, used)
        require(self.peak <= self.args.max_mib * MIB, "Local profile exceeded the trial ceiling")
        return used

    def send(self, phase, **data):
        self.node.rpc("message", project=self.project, channel="project",
                      text=encode(dict(run=self.run_id, phase=phase, **data)))

    def until(self, label, inspect, *, end=None):
        start = time.monotonic()
        if end is None:
            end = start + self.args.deadline
        samples = PhaseSamples()
        phase = label if isinstance(label, str) and label in WAIT_PHASES else "unknown phase"
        cycle = getattr(self, "cycle", None)
        if type(cycle) is not int or not 1 <= cycle <= 90:
            cycle = None

        def record():
            self.wait_report = dict(phase=phase, cycle=cycle, through_ms=samples.at, **samples.summary())

        record()
        while time.monotonic() < end:
            snapshot = self.state()
            observed = time.monotonic()
            if observed >= end:
                break
            samples.observe(snapshot, round((observed - start) * 1000), guest=phase == "safe VM capacity")
            record()
            value = inspect(snapshot)
            remaining = end - time.monotonic()
            if remaining <= 0:
                break
            if value is not None:
                self.wait_report = None
                return value
            self.stop.wait(min(0.5, remaining))
        samples.advance(max(0, round((end - start) * 1000)))
        record()
        raise PhaseTimeout(f"Timed out waiting for {phase} {encode(samples.summary())}")

    def barrier(self, phase, *, end=None):
        def gather(snapshot):
            result = {}
            for msg in snapshot["view"]["messages"]:
                if msg["channel"] != "project":
                    continue
                event = json.loads(msg["text"])
                require(event["run"] == self.run_id and msg["author"] in self.members,
                        "Unknown test run or sender")
                if event["phase"] == phase:
                    require(msg["author"] not in result, "Duplicate test milestone")
                    result[msg["author"]] = event
            if set(result) == set(self.members):
                return result
        return self.until(phase, gather, end=end)

    def connect(self):
        manifest = json.loads(self.state()["view"]["spec"]["vision"])
        self.members = manifest.pop("members")
        self.run_id = manifest.pop("run")
        require(manifest == options(self.args), "Local trial settings differ from the signed plan")
        require(len(set(self.members)) == len(self.members) == self.args.size
                and self.members[0] == self.owner and self.device in self.members,
                "Invalid participant list")
        self.index = self.members.index(self.device)

        def active(snapshot):
            grants = snapshot["policy"]["grants"]
            if set(grants) != set(self.members):
                return None
            for member in self.members[1:]:
                grant = grants[member]
                require(grant["role"] == "contributor" and not grant["trusted"],
                        "Unexpected execution authority")
            return True
        self.until("signed membership", active, end=self.enrollment_end)
        self.pair()

    def pair(self):
        self.check_daemon()
        self.send("hello", ticket=self.node.rpc("ticket", project=self.project),
                  system=platform.system(), arch=platform.machine(), **self.build)
        participants = self.barrier("hello", end=self.enrollment_end)
        self.enrollment_end = None
        digest = builds_digest((d, participants[d]) for d in self.members)
        require(self.builds is None or self.builds == digest, "Participants changed builds between cycles")
        self.builds = digest
        for device in self.members:
            if device == self.device:
                continue
            contact = participants[device]["ticket"]
            self.node.rpc("pair", ticket=contact)
        self.send("paired", builds_sha256=self.builds)
        require(all(m.get("builds_sha256") == self.builds for m in self.barrier("paired").values()),
                "Peers disagree on the daemon versions or binaries")
        output(phase="paired", run=self.run_id, index=self.index,
               systems=[participants[d]["system"] for d in self.members],
               local_rehearsal=self.node.mode == "local")

    def verify_recovery(self, count, reference):
        """Restore under the same disposable identity, with networking disabled."""
        snapshot = self.root / "backup"
        self.node.rpc("backup", path=str(snapshot))
        self.size()
        restore = self.root / "restore"
        command = [self.node.command[0], "--home", restore, "--key-file", self.node.key]
        owner = json.loads(subprocess.check_output(command + ["restore", snapshot],
                                                   cwd=self.root, timeout=240))
        require(owner["device"] == self.device and self.project in owner["projects"],
                "Snapshot belongs to another identity or project")
        with snapshot.open("rb") as file:
            marker = self.run_id.encode()
            carry = b""
            while block := file.read(MIB):
                require(marker not in carry + block, "Plaintext test marker in backup")
                carry = block[-len(marker):]
        child = subprocess.Popen(command + ["serve", "--offline"], cwd=self.root,
                                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        try:
            until = time.monotonic() + 60
            while not (restore / "control.sock").exists():
                require(child.poll() is None and time.monotonic() < until, "Restore did not start")
                time.sleep(.15)
            reader = Control(restore)
            restored = reader.rpc("status", project=self.project)
            require(not restored["network"], "Recovery started with an open network")
            self.check_daemon(restored)
            safety(restored, self.device == self.owner, self.project)
            require(full_history(reader, self.project, count) == reference, "Restored decisions differ")
            self.size()
        finally:
            child.terminate()
            try:
                child.wait(timeout=20)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=10)

    def write_sample(self, values):
        require(not self.stop.is_set(), "Trial stopped")
        text = secrets.token_hex(32)
        self.node.rpc("note", project=self.project,
                      note=dict(title=f"Station {self.index} sample {len(values)}",
                                text=text, evidence=[], alternatives=[], links=[]))
        values.append(text)

    def confirm_history(self, own_samples):
        """Require a paginated history, independent restores and signed writer receipts."""
        args = self.args
        count = len(own_samples)
        expected = count * args.size
        writers = []
        proof = full_history(self.node, self.project, expected,
                             lambda records: writers.extend(writer_digests(records, args.size, count)))
        local_digest = hashlib.sha256(encode(own_samples).encode()).hexdigest()
        require(writers[self.index] == local_digest, "Signed history differs from this writer's inputs")
        self.check_daemon()
        self.verify_recovery(expected, proof)
        self.send("recovered", count=expected, ids=proof[0], digest=proof[1], written=local_digest)
        for device, receipt in self.barrier("recovered").items():
            require(receipt["written"] == writers[self.members.index(device)],
                    "Signed history differs from another writer's inputs")
            require(receipt["count"] == expected and (receipt["ids"], receipt["digest"]) == proof,
                    "A peer restored a different history")
        self.send("confirmed")
        self.barrier("confirmed")
        return proof

    def exercise(self):
        self.connect()
        args = self.args
        baseline = self.size()
        count = math.ceil(args.seconds / args.interval)
        expected = count * args.size
        own_samples = []
        started = time.monotonic()
        for seq in range(count):
            target = started + seq * args.interval
            self.stop.wait(max(0, target - time.monotonic()))
            require(time.monotonic() - target < args.deadline, "Participant missed its write window")
            self.state()
            self.write_sample(own_samples)
            # Stop only this process's child daemon. Delivery may race a crash.
            # Stagger outages across devices so other peers can keep writing.
            restart = (seq + 1 + self.index) % args.disrupt_every == 0
            if restart:
                when = time.monotonic()
                self.node.stop(crash=True)
                self.stop.wait(min(5, args.interval * .25))
                self.restart()
                self.longest_restart = max(self.longest_restart, time.monotonic() - when)
                self.restarts += 1
            present = self.state()["decision_count"]
            require(0 <= present <= expected, "Unexpected decision count")
            lag = max(0, (seq + 1) * args.size - present)
            self.worst_lag = max(self.worst_lag, lag)
            used = self.size()
            if seq % 20 == 0 or restart:
                output(phase="writing", index=self.index, local_notes=seq+1, visible_notes=present,
                       elapsed=round(time.monotonic()-started, 2), bytes=used, restarts=self.restarts)
        self.stop.wait(max(0, started + args.seconds - time.monotonic()))
        finished = time.monotonic()

        next_report = 2

        def complete(snapshot):
            nonlocal next_report
            total = snapshot["decision_count"]
            require(total <= expected, "Unexpected extra decisions")
            waiting = time.monotonic() - finished
            if waiting >= next_report or total == expected:
                sample = sync_sample(snapshot, self.project)
                if waiting >= 2 or sample["reconnects"]:
                    output(phase="catchup", index=self.index, seconds=round(waiting, 2),
                           missing=expected-total, **sample)
                next_report = waiting + 5
            return True if total == expected else None

        self.until("all test decisions", complete)
        catchup = time.monotonic()-finished
        proof = self.confirm_history(own_samples)
        # Let peers finish any in-flight pull before the temporary profile exits.
        self.stop.wait(min(18, args.interval * 2))
        self.check_daemon()
        self.size()
        output(result="passed", run=self.run_id, index=self.index, nodes=args.size,
               builds_sha256=self.builds, **self.build,
               device=self.device, system=platform.system(), arch=platform.machine(),
               members_sha256=hashlib.sha256(encode(self.members).encode()).hexdigest(),
               schedule=options(args), profile_limit_bytes=args.max_mib*MIB,
               local_rehearsal=self.node.mode == "local", notes=expected, restored=True,
               verified_writers=args.size, writes_per_participant=count,
               elapsed=round(finished-started, 2), restarts=self.restarts,
               restart_seconds=round(self.longest_restart, 2),
               final_sync_seconds=round(catchup, 2), worst_round_lag=self.worst_lag,
               initial_bytes=baseline, peak_bytes=self.peak, decisions_sha256=proof[1])
        return self.run_id


@contextlib.contextmanager
def temporary_node(args):
    with tempfile.TemporaryDirectory(prefix="kr-trial-") as directory:
        root = Path(directory).resolve()
        binary = root / "kithraild"
        shutil.copy2(args.binary, binary)
        node = trial_node(root, binary, args)
        try:
            yield node
        finally:
            node.stop()


def collect_results(tasks):
    """Record each local wait before the first timeout stops the group."""
    results = []
    for future in concurrent.futures.as_completed(tasks):
        try:
            results.append(future.result())
        except PhaseTimeout as error:
            # Index follows the invitation order. Only the reporting peer
            # gets the full deadline. Others stop at their last observation,
            # or have no active wait. Do not ask a busy daemon for more data.
            peers = [dict(index=i, wait=runner.wait_report, reported_timeout=task is future)
                     for i, (task, runner) in enumerate(tasks.items())]
            error.add_note("Local peer observations " + encode(peers))
            raise
    return results


def rehearse(args, stop, *, prepare=temporary_node, create_project=create, trial=Trial):
    """Exercise the same public card, invite and session paths on one host."""
    with contextlib.ExitStack() as stack:
        nodes = [stack.enter_context(prepare(args)) for _ in range(args.size)]
        owner = nodes[0]
        cards = [parse_card(card(node.device)) for node in nodes[1:]]
        project, packages = create_project(owner, cards, args)
        for node, package in zip(nodes[1:], packages):
            file = node.path.parent / "transfer.invite"
            file.write_text(encode(package))
            packet = open_package(file, owner.device["id"])
            require(accept(node, packet) == project, "Unexpected project")
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.size) as pool:
            participants = [trial(n, project, owner.device["id"], args, stop) for n in nodes]
            tasks = {pool.submit(runner.exercise): runner for runner in participants}
            try:
                return collect_results(tasks)
            finally:
                stop.set()


def cpu_report(args, binary, runs, elapsed, before, after):
    """Include every reaped test child, even a daemon that crashed mid-round."""
    require(len(runs) == args.size and runs[0] and len(set(runs)) == 1,
            "CPU measurement must cover one complete trial")
    cpu = ((after.children_user - before.children_user)
           + (after.children_system - before.children_system))
    decisions = args.size * math.ceil(args.seconds / args.interval)
    # Derive rates from the published totals so the verifier can reproduce them.
    elapsed, cpu = round(elapsed, 3), round(cpu, 3)
    require(cpu > 0 and elapsed > 0 and decisions > 0, "Invalid process accounting")
    return dict(phase="local_cpu", run=runs[0], daemon_sha256=binary, size=args.size, decisions=decisions,
                interval=args.interval, disrupt_every=args.disrupt_every,
                elapsed=elapsed, cpu_seconds=cpu,
                mean_cores=round(cpu / elapsed, 3), cpu_ms_per_decision=round(cpu * 1000 / decisions, 3))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["local", "owner", "peer"])
    parser.add_argument("--owner-id", help="Verified disposable owner fingerprint, required on each peer")
    parser.add_argument("--binary", required=True, type=Path, help="Path to the trusted kithraild executable")
    parser.add_argument("--size", type=int, default=3, help="Total computers including owner")
    parser.add_argument("--seconds", type=int, default=7*86400)
    parser.add_argument("--interval", type=int, default=300)
    parser.add_argument("--disrupt-every", type=int, default=12)
    parser.add_argument("--deadline", type=int, default=1800, help="Seconds per phase outside initial network enrollment")
    parser.add_argument("--max-mib", type=int, default=1024)
    parser.add_argument("--measure-cpu", action="store_true",
                        help="Include child CPU time through shutdown on a local POSIX rehearsal")
    args = parse_trial_args(parser)
    if args.measure_cpu and (args.mode != "local" or os.name != "posix"):
        parser.error("Child CPU accounting requires local mode on a POSIX host")
    if not __debug__:
        parser.error("Run without Python optimization to keep verification assertions active")
    if (args.mode == "peer") != bool(args.owner_id) or (
            args.owner_id and not re.fullmatch("[a-f0-9]{64}", args.owner_id)):
        parser.error("Specify the expected --owner-id only on a peer")
    if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
        parser.error("Specify a built kithraild program")
    if not (3 <= args.size <= 8 and 1 <= args.interval <= args.seconds
            and args.disrupt_every >= args.size and args.deadline >= 15 and args.max_mib >= 16):
        parser.error("Invalid limits, timing or participant count")
    args.binary = args.binary.resolve()
    os.umask(0o077)
    stop = threading.Event()

    def cancel(*_):
        stop.set()
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, cancel)
    signal.signal(signal.SIGINT, cancel)
    if args.mode == "local":
        if args.measure_cpu:
            binary = executable_digest(args.binary)
            started, before = time.monotonic(), os.times()
        runs = rehearse(args, stop)
        if args.measure_cpu:
            elapsed, after = time.monotonic() - started, os.times()
            require(binary == executable_digest(args.binary), "Rehearsal binary changed")
            output(**cpu_report(args, binary, runs, elapsed, before, after))
    else:
        with temporary_node(args) as node:
            project, end = enroll(node, args)
            owner = args.owner_id or node.device["id"]
            Trial(node, project, owner, args, stop, enrollment_end=end).exercise()


if __name__ == "__main__":
    main()
