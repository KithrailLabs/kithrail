"""Endurance protocol for the disposable three-party development trial.

Every round uses a new example project. Only the previously verified owner
can invite the same participants into the next round. No production profile
or credential is used. Metrics are printed locally, never sent to the team.
"""
import hashlib
import json
import platform
import time

from fleet_soak import Trial, accept, encode, output, require


def arguments(parser):
    parser.add_argument("--cycles", type=int, default=1, help="Exercise fresh projects, 1 to 90")
    parser.add_argument("--interval", type=int, default=0, help="Minimum seconds between round starts")
    parser.add_argument("--restart-every", type=int, default=0,
                        help="Kill the stopped test daemons and recover after every N rounds")
    parser.add_argument("--max-mib", type=int, default=8192,
                        help="Stop if sampled private trial storage exceeds this many MiB")


def valid(args):
    return (1 <= args.cycles <= 90 and 0 <= args.interval <= 43200
            and (args.cycles > 1 or args.interval == 0)
            and 0 <= args.restart_every <= args.cycles and 1 <= args.max_mib <= 524288)


def schedule(args, cycle):
    # Device-specific resources and foreground inference permission are
    # intentionally absent. A network message can never change these.
    return dict(version=1, cycle=cycle, cycles=args.cycles, interval=args.interval,
                restart_every=args.restart_every)


def next_packet(messages, owner, recipient, project, cycle):
    packets = []
    for message in messages:
        if (message["author"] != owner or message["channel"] != {"direct": recipient}
                or message.get("agent") is not None):
            continue
        body = json.loads(message["text"])
        require(body.get("previous") == project and body.get("cycle") == cycle,
                "Out-of-order project invitation")
        packet = body["packet"]
        require(isinstance(packet, dict) and set(packet) == {"owner", "invite", "ticket"}
                and packet["owner"] == owner and all(isinstance(v, str) and v for v in packet.values()),
                "Malformed next invitation or different owner")
        packets.append(packet)
    require(len(packets) <= 1, "Multiple invitations for the same round")
    return packets[0] if packets else None


def counters(state):
    records = state["model_usage"]
    require(not state["accounts"] and all(r["provider"] == "local" for r in records),
            "An external provider or billing account was involved")
    fields = ("calls", "input", "output", "unreported", "interruptions", "failures", "millis")
    usage = {key: sum(r[key] for r in records) for key in fields}
    usage["tokens"] = usage["input"] + usage["output"]
    outcomes = state["metrics"]
    counts = ("objectives", "accepted", "first_pass", "regressions", "duplicate_attempts",
              "review_count", "accurate_reviews", "recovered")
    return dict(local=usage, project={k: outcomes[k] for k in counts})


def digest(previous, cycle, project, members, report):
    payload = dict(previous=previous, cycle=cycle, project=project, members=members, report=report)
    return hashlib.sha256(encode(payload).encode()).hexdigest()


class Series(Trial):
    """Subclasses supply a scope check, one exercise and evidence verification."""

    def check_projects(self, state):
        active = {p["id"] for p in state["projects"]}
        expected = {self.node.reference, self.project}
        # Membership of earlier rounds expires. It must never be renewed
        # just to keep a test running.
        require(expected <= active <= expected | self.completed, "Unexpected project inventory")
        self.size()

    def fresh_project(self):
        old = self.project
        if self.device == self.owner:
            grants = self.state()["policy"]["grants"]
            cards = [grants[peer]["device"] for peer in self.members[1:]]
            require([d["id"] for d in cards] == self.members[1:], "Device identities changed")
            project, packets = self.create_next(cards, self.cycle + 1)
            for peer, packet in zip(self.members[1:], packets, strict=True):
                # The sealed invite also travels in a private direct message.
                body = encode(dict(previous=old, cycle=self.cycle+1, packet=packet))
                self.node.rpc("message", project=old, channel={"direct": peer}, text=body)
        else:
            packet = self.until("next invitation", lambda s: next_packet(
                s["view"]["messages"], self.owner, self.device, old, self.cycle+1))
            project = accept(self.node, packet)
        require(project not in self.completed | {old, self.node.reference}, "Replayed project")
        self.completed.add(old)
        self.project = project

    def check_stopped(self):
        state = self.state()
        require(not state["enrolled"] and not state["bindings"] and not state["jobs"]
                and not state["contribution"]["enabled"] and not state["accounts"],
                "A previous execution grant or active job survived")
        return state

    def exercise(self):
        self.completed = set()
        chain = None
        initial = self.size()
        started = time.monotonic()
        for cycle in range(1, self.args.cycles + 1):
            self.cycle = cycle
            tick = started if cycle == 1 else time.monotonic()
            report = self.run_cycle()
            readings = counters(self.state())
            chain = digest(chain, cycle, self.project, self.members, report)
            self.send("verified", digest=chain)
            require(all(m["digest"] == chain for m in self.barrier("verified").values()),
                    "The peers reported different outcomes")
            self.node.rpc("detach", project=self.project)
            # Only the agreement reached by all participants in this round
            # can stand in for the enrollment that we just removed.
            self.released_project = self.project
            self.released_report = report
            self.check_stopped()
            self.send("released")
            self.barrier("released")
            restart = None
            if self.args.restart_every and cycle % self.args.restart_every == 0:
                mark = time.monotonic()
                self.node.stop(crash=True)
                self.restart()
                restored = self.check_stopped()
                self.reopen_report(restored, report)
                restart = round(time.monotonic() - mark, 3)
                self.longest_restart = max(self.longest_restart, restart)
                self.restarts += 1
            self.send("done", digest=chain)
            require(all(m["digest"] == chain for m in self.barrier("done").values()),
                    "Peer could not confirm the completed result")
            self.check_daemon()
            output(phase="cycle", cycle=cycle, run=self.project, index=self.index,
                   builds_sha256=self.builds, **self.build,
                   started_offset=round(tick-started, 2),
                   duration_seconds=round(time.monotonic()-tick, 2), restart_seconds=restart,
                   bytes=self.size(), series_sha256=chain, **readings, **report)
            if cycle < self.args.cycles:
                remaining = tick + self.args.interval - time.monotonic()
                if remaining > 0:
                    require(not self.stop.wait(remaining), "Trial interrupted between rounds")
                # Delay accepting new work until each operator is ready.
                self.check_stopped()
                self.send("next", digest=chain)
                require(all(m["digest"] == chain for m in self.barrier("next").values()),
                        "Inconsistent prior history before next round")
                self.fresh_project()
        require(not self.stop.wait(5), "Trial interrupted before confirmation")
        self.check_daemon(self.check_stopped())
        output(result="passed", run=self.project, index=self.index, role=self.roles[self.index],
               builds_sha256=self.builds, **self.build,
               local_rehearsal=self.args.mode=="local", cycles=self.args.cycles,
               device=self.device, system=platform.system(), arch=platform.machine(),
               interval=self.args.interval, restart_every=self.args.restart_every,
               elapsed_seconds=round(time.monotonic()-started, 2), restarts=self.restarts,
               longest_restart_seconds=self.longest_restart, series_sha256=chain,
               initial_bytes=initial, peak_bytes=self.peak, **report)
