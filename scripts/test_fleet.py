"""Network-free input checks or a local dress rehearsal of the file handoff."""
import argparse
import asyncio
from concurrent.futures import Future, ThreadPoolExecutor
import contextlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from types import SimpleNamespace
from unittest.mock import Mock, patch
from fleet_soak import (PhaseTimeout, Trial, card, collect_results, enroll, enrollment_window, options,
                        parse_card, open_package, output, parse_trial_args, require, sync_sample,
                        trial_node, writer_digests)


class TestInputs(unittest.TestCase):
    def wait_trial(self, readings, deadline):
        # Receipt times include both RPC latency and the preceding wait.
        clock = SimpleNamespace(now=100.0, waits=[])
        def wait(seconds):
            clock.now += seconds
            clock.waits.append(seconds)

        observations = iter(readings)
        def state():
            delay, snapshot = next(observations)
            clock.now += delay
            return snapshot

        node = SimpleNamespace(device={"id": "private device"}, path=Path("private/path"))
        trial = Trial(node, "private project", "private owner", SimpleNamespace(deadline=deadline),
                      SimpleNamespace(wait=wait))
        trial.state = state
        return trial, clock

    def timeout_summary(self, trial, clock, inspect=lambda _: None, label="approved proposal and evidence"):
        with (patch("fleet_soak.time.monotonic", lambda: clock.now),
              self.assertRaisesRegex(RuntimeError, "^Timed out waiting for ") as caught):
            trial.until(label, inspect)
        message = str(caught.exception)
        self.assertNotIn("private", message)
        self.assertLess(len(message), 1024)
        phase, summary = message.split(" {", 1)
        self.assertEqual(phase, "Timed out waiting for " + (
            "unknown phase" if "private" in label else label))
        return json.loads("{" + summary)

    def test_phase_timeout_uses_observed_intervals_and_clips_the_last_wait(self):
        free = dict(contribution={"enabled": True}, blocked=None, jobs=[])
        busy = dict(free, jobs=[dict(label="private task", agent="private agent")])
        trial, clock = self.wait_trial([
            (.75, dict(busy, blocked="CPU limit")),
            (.25, dict(free, blocked="Waiting for CPU load to settle")),
            (.25, busy), (.5, free), (.25, dict(free, blocked="private hold")),
            (.25, free), (.25, busy),
        ], 5.75)
        report = self.timeout_summary(trial, clock)
        self.assertEqual(clock.waits, [.5]*6 + [.25])
        self.assertEqual(report, dict(
            samples=7, last="ungated", unobserved_ms=750,
            counts=dict(cpu=1, cpu_wait=1, ungated=4, unknown=1),
            dwell_ms=dict(cpu=750, cpu_wait=750, ungated=2750, unknown=750),
            longest_ungated_ms=1750, job_samples=3, job_ms=2000))

    def test_phase_timeout_sanitizes_unknown_samples_and_separates_resource_holds(self):
        free = dict(contribution={"enabled": True}, blocked=None, jobs=[])
        reasons = ["GPU limit", "Waiting for GPU load to settle", "Memory pressure",
                   "Waiting for memory to settle", "Waiting for inactivity", "AC power required",
                   "Thermal pressure", "Waiting for a fresh temperature reading"]
        states = [dict(free, blocked=reason) for reason in reasons]
        states += [dict(free, contribution={"enabled": False}), {},
                   dict(free, jobs="private job"), dict(free, blocked=["private address"])]
        states += [dict(free, blocked=f"private account {i}") for i in range(500)]
        trial, clock = self.wait_trial(((0, row) for row in states), len(states)/2)
        report = self.timeout_summary(trial, clock, label="private label")
        self.assertEqual(report["counts"], dict(
            gpu=1, gpu_wait=1, memory=1, memory_wait=1, idle_wait=1, wait=1,
            thermal=1, thermal_wait=1, disabled=1, unknown=503))
        self.assertEqual(report["dwell_ms"], {k: n*500 for k, n in report["counts"].items()})
        self.assertEqual(report["longest_ungated_ms"], 0)
        self.assertEqual(report["last"], "unknown")

    def test_phase_timeout_never_grants_early_or_late_eligibility(self):
        free = dict(contribution={"enabled": True}, blocked=None, jobs=[])
        inspect = Mock(return_value=True)
        trial, clock = self.wait_trial([(2, free)], 1)
        report = self.timeout_summary(trial, clock, inspect)
        inspect.assert_not_called()
        self.assertEqual((report["samples"], report["last"], report["unobserved_ms"]), (0, None, 1000))
        self.assertEqual(report["longest_ungated_ms"], 0)
        self.assertFalse(report["dwell_ms"])

        trial, clock = self.wait_trial([(.25, free), (1, dict(free, blocked="CPU limit"))], 1)
        report = self.timeout_summary(trial, clock)
        self.assertEqual((report["samples"], report["longest_ungated_ms"]), (1, 750))
        self.assertEqual(report["dwell_ms"], {"ungated": 750})

        trial, clock = self.wait_trial([(.25, free)], 1)
        def late_success(_):
            clock.now += 1
            return True
        self.assertEqual(self.timeout_summary(trial, clock, late_success)["longest_ungated_ms"], 750)
        self.assertFalse(clock.waits)

    def test_phase_success_and_inspection_failures_have_no_extra_output(self):
        from io import StringIO
        trial, clock = self.wait_trial([(0, {}), (0, {}), (0, {})], 1)
        with (patch("fleet_soak.time.monotonic", lambda: clock.now),
              contextlib.redirect_stdout(StringIO()) as trace,
              contextlib.redirect_stderr(StringIO()) as error):
            self.assertIs(trial.until("ready", Mock(side_effect=[None, False])), False)
            self.assertIsNone(trial.wait_report)
            with self.assertRaisesRegex(ValueError, "inspection failed"):
                trial.until("ready", Mock(side_effect=ValueError("inspection failed")))
        self.assertEqual(clock.waits, [.5])
        self.assertEqual((trace.getvalue(), error.getvalue()), ("", ""))

    def test_local_timeout_attributes_other_peers_only_through_their_observations(self):
        free = dict(contribution={"enabled": True}, blocked=None, jobs=[])
        busy = dict(free, jobs=[{"label": "private work"}])
        cpu = dict(free, blocked="CPU limit")
        paused = dict(free, contribution={"enabled": False})
        author, clock = self.wait_trial([(0, free)] * 4, 2)
        validator, active = self.wait_trial([(0, busy), (.25, cpu), (0, busy)], 2)
        reviewer, waiting = self.wait_trial([(.125, paused)], 2)
        author.cycle = validator.cycle = 11
        reviewer.cycle = "private identifier"
        with (patch("fleet_soak.time.monotonic", lambda: clock.now),
              self.assertRaises(PhaseTimeout) as timed_out):
            author.until("approved proposal and evidence", lambda _: None)
        first = Future()
        first.set_exception(timed_out.exception)
        tasks = {first: author, Future(): validator, Future(): reviewer}

        def collect(_):
            with self.assertRaises(PhaseTimeout) as failure:
                collect_results(tasks)
            self.assertIs(failure.exception, timed_out.exception)
            return True

        def during_review(_):
            if active.now == 100:
                return None
            if active.now == 100.75:
                with patch("fleet_soak.time.monotonic", lambda: waiting.now):
                    reviewer.until("private phase", collect)
                return None
            return True

        with patch("fleet_soak.time.monotonic", lambda: active.now):
            validator.until("approved proposal and evidence", during_review)
        note, = timed_out.exception.__notes__
        self.assertNotIn("private", note)
        owner, voter, deferred = json.loads(note.removeprefix("Local peer observations "))
        self.assertEqual([row["index"] for row in (owner, voter, deferred)], [0, 1, 2])
        self.assertEqual([row["reported_timeout"] for row in (owner, voter, deferred)],
                         [True, False, False])
        self.assertEqual(owner["wait"]["through_ms"], 2000)
        self.assertEqual(voter["wait"]["cycle"], 11)
        self.assertEqual(voter["wait"]["through_ms"], 750)
        self.assertEqual(voter["wait"]["counts"], {"ungated": 1, "cpu": 1})
        self.assertEqual(voter["wait"]["job_ms"], 750)
        self.assertEqual(deferred["wait"]["through_ms"], 125)
        self.assertEqual(deferred["wait"]["last"], "disabled")
        self.assertIsNone(deferred["wait"]["cycle"])
        self.assertIsNone(validator.wait_report)
        self.assertIsNone(reviewer.wait_report)

    def test_network_mode_is_explicit_before_starting_a_device(self):
        from soak import Node
        with (tempfile.TemporaryDirectory() as folder,
              patch("soak.subprocess.check_output", return_value=b'"temporary"') as init,
              patch("soak.subprocess.Popen") as launch,
              patch.object(Node, "rpc") as rpc):
            root = Path(folder)
            with self.assertRaises(TypeError):
                Node(root, Path("test-daemon"), "invalid")
            for invalid in (dict(mode=""), dict(mode=None), dict(mode="owner", port=9000),
                            dict(mode="local", peer_port=9000), dict(mode="offline", peer_port=9000),
                            dict(mode="peer", peer_port=0), dict(mode="owner", peer_port=65536)):
                with self.assertRaisesRegex(ValueError, "network mode|fixed peer port"):
                    Node(root, Path("test-daemon"), "invalid", **invalid)
            init.assert_not_called()
            launch.assert_not_called()
            launch.return_value.poll.return_value = None
            for options, expected in [(dict(mode="offline"), ["--offline"]),
                                      (dict(mode="local", port=9000), ["--loopback", "--port", "9000"]),
                                      (dict(mode="owner"), []), (dict(mode="peer"), [])]:
                rpc.side_effect = ["temporary", dict(network=options["mode"] != "offline",
                                                     loopback_only=options["mode"] == "local")]
                node = Node(root, Path("test-daemon"), "test", **options)
                self.assertEqual(launch.call_args.args[0], node.command + ["serve", *expected])
            for snapshot in ({}, dict(network=False, loopback_only=False),
                             dict(network=True, loopback_only=False)):
                rpc.side_effect = ["temporary", snapshot]
                with self.assertRaisesRegex(RuntimeError, "wrong network mode"):
                    Node(root, Path("test-daemon"), "invalid", mode="local")
                launch.return_value.kill.assert_called()

    def test_fixed_peer_port_survives_restart_and_never_falls_back(self):
        def parse(*argv):
            parser = argparse.ArgumentParser()
            parser.add_argument("mode")
            with patch("sys.argv", ["trial", *argv]):
                return parse_trial_args(parser)

        for invalid in (["local"], ["peer", "--loopback"], ["owner", "--loopback"]):
            with patch("sys.stderr"), self.assertRaises(SystemExit):
                parse(*invalid, "--peer-port", "45220")
        for invalid in ("0", "1023", "65536", "automatic"):
            with patch("sys.stderr"), self.assertRaises(SystemExit):
                parse("owner", "--peer-port", invalid)
        with (tempfile.TemporaryDirectory() as folder,
              patch("soak.subprocess.check_output", return_value=b'"device"'),
              patch("soak.subprocess.Popen") as launch, patch("soak.Node.rpc") as rpc):
            root = Path(folder)
            status = dict(network=True, loopback_only=False, custom_network=True)
            launch.return_value.poll.return_value = None
            for role, port in (("owner", "1024"), ("peer", "65535")):
                args = parse(role, "--peer-port", port)
                rpc.side_effect = ["device", status] * 2
                node = trial_node(root, Path("test-daemon"), args)
                node.stop(crash=True)
                node.start()
                expected = node.command + ["serve", "--port", port]
                self.assertEqual([c.args[0] for c in launch.call_args_list[-2:]], [expected] * 2)
                node.stop()
            rpc.side_effect = ["device", dict(status, custom_network=False)]
            with self.assertRaisesRegex(RuntimeError, "wrong network mode"):
                trial_node(root, Path("test-daemon"), args)
            launch.reset_mock()
            launch.return_value.poll.return_value = 1
            with self.assertRaisesRegex(RuntimeError, "did not start"):
                trial_node(root, Path("test-daemon"), args)
            launch.assert_called_once()
            self.assertEqual(launch.call_args.args[0], expected)

    def test_invitation_handoff_uses_local_cutoffs_without_changing_the_packet(self):
        def device(letter):
            return dict(id=letter*64, endpoint="e"*64, encryption="f"*64)

        with (tempfile.TemporaryDirectory() as folder, patch("builtins.print"),
              patch("fleet_soak.output") as emit, patch("fleet_soak.time.monotonic", return_value=10)):
            owner = SimpleNamespace(mode="owner", path=Path(folder)/"owner", device=device("a"))
            packet = dict(owner=owner.device["id"], invite="sealed", ticket="contact")
            owner.rpc = Mock(side_effect=[dict(project="trial"), {}, packet, packet])
            args = SimpleNamespace(mode="owner", size=3, seconds=120, interval=2, disrupt_every=6)
            with patch("builtins.input", side_effect=[card(device(key)) for key in ("b", "c")]):
                self.assertEqual(enroll(owner, args), ("trial", 3610))
            self.assertEqual([c.kwargs["ttl"] for c in owner.rpc.call_args_list[-2:]], [3600, 3600])
            peer = SimpleNamespace(mode="peer", device=device("b"),
                                   rpc=Mock(side_effect=[dict(project="trial"), {}]))
            invite = Path(folder)/(peer.device["id"] + ".invite")
            self.assertEqual(open_package(invite, owner.device["id"]), packet)
            with (patch("builtins.input", return_value=str(invite)),
                  patch("fleet_soak.time.monotonic", return_value=23)):
                result = enroll(peer, SimpleNamespace(mode="peer", owner_id=owner.device["id"]))
            self.assertEqual(result, ("trial", 3623))
            self.assertEqual([c.kwargs["role"] for c in emit.call_args_list], ["owner", "peer"])

    def test_initial_network_hello_has_one_deadline_and_never_extends_later_phases(self):
        args = SimpleNamespace(size=3, seconds=120, interval=2, disrupt_every=6, deadline=1800)
        members = ["private owner", "private device", "third"]
        plan = dict(members=members, run="run", **options(args))
        roster = dict(policy=dict(grants={m: dict(role="contributor", trusted=False) for m in members}))
        hello = dict(run="run", phase="hello", ticket="private", system="test", arch="test",
                     release="0.1.16", daemon_sha256="a"*64)
        replies = dict(view=dict(messages=[dict(channel="project", author=m, text=json.dumps(hello))
                                          for m in members]))
        for delay, phase, elapsed in [(2699, "paired", 1800), (3599, "hello", 3599)]:
            trial, clock = self.wait_trial([
                (0, dict(view=dict(spec=dict(vision=json.dumps(plan))))), (1, roster),
                (delay, replies), (1800, {})], 1800)
            trial.args = args
            trial.check_daemon = Mock()
            trial.build = {}
            trial.node.rpc = Mock(return_value="ticket")
            with (patch("fleet_soak.time.monotonic", lambda: clock.now),
                  patch("fleet_soak.time.time", return_value=0), patch("fleet_soak.output") as emit):
                self.assertIsNone(enrollment_window(SimpleNamespace(mode="local")))
                emit.assert_not_called()
                trial.enrollment_end = enrollment_window(SimpleNamespace(mode="owner"))
                emit.assert_called_once_with(phase="enrollment", role="owner",
                                             local_hello_by_utc="1970-01-01T01:00:00Z")
                with self.assertRaisesRegex(PhaseTimeout, "waiting for " + phase):
                    trial.connect()
            self.assertEqual(trial.wait_report["through_ms"], elapsed * 1000)
            self.assertEqual(trial.enrollment_end is None, phase == "paired")

    def test_slow_first_open_does_not_repeat_setup_or_hide_a_timeout(self):
        from soak import Node
        from io import StringIO
        with (tempfile.TemporaryDirectory() as folder,
              patch("soak.subprocess.check_output", return_value=b'"temporary"') as init,
              patch.object(Node, "start") as start,
              patch("soak.time.monotonic", side_effect=[0, 23.5, 30]),
              contextlib.redirect_stderr(StringIO()) as log):
            root = Path(folder)
            node = Node(root, Path("test-daemon"), "local", mode="offline")
            self.assertEqual(node.device, "temporary")
            init.assert_called_once_with(node.command + ["init"], cwd=root, timeout=90)
            self.assertIn("23.5 seconds", log.getvalue())
            start.assert_called_once_with()
            init.side_effect = subprocess.TimeoutExpired("init", 90)
            with self.assertRaisesRegex(RuntimeError, "device setup.*90 seconds"):
                Node(root, Path("test-daemon"), "other", mode="offline")
            self.assertEqual(init.call_count, 2)
            start.assert_called_once_with()

    def test_cpu_accounting_covers_restarts_and_only_counts_children(self):
        from fleet_soak import cpu_report
        args = SimpleNamespace(size=8, interval=15, seconds=119, disrupt_every=8)
        before = SimpleNamespace(children_user=9, children_system=2, user=0)
        after = SimpleNamespace(children_user=129, children_system=42, user=230)
        runs = ["a"*32]*args.size
        result = cpu_report(args, "test", runs, 128, before, after)
        self.assertEqual(result["run"], runs[0])
        self.assertEqual(result["decisions"], 64)
        self.assertEqual(result["mean_cores"], 1.25)
        self.assertEqual(result["cpu_ms_per_decision"], 2500)
        with self.assertRaises(RuntimeError):
            cpu_report(args, "test", runs, 128, after, before)
        for broken in (runs[1:], runs[1:]+["b"*32], [None]*args.size):
            with self.assertRaises(RuntimeError):
                cpu_report(args, "test", broken, 128, before, after)
        rounded = cpu_report(args, "test", runs, 128.0004, before,
                             SimpleNamespace(children_user=129.0004, children_system=42))
        self.assertEqual(rounded, result)

    def test_restart_trial_rotates_the_latest_peer_and_requires_all_receipts(self):
        from verify_peer_restart import stagger, summary
        args = SimpleNamespace(size=3, initial=2016, restart_rounds=6,
                               stagger_ms=(0, 250, 750, 1500, 100, 500),
                               write_ms=28, outage_ms=250)
        self.assertEqual([stagger(args, 0, i) for i in range(3)], [0, 0, 0])
        self.assertEqual([stagger(args, 3, i) for i in range(3)], [0, 1500, 3000])
        self.assertEqual({min(range(3), key=lambda i: stagger(args, n, i))
                          for n in range(1, 4)}, {0, 1, 2})
        rows = [dict(proof=("ids", "content"), builds="participants", release="0.1.3",
                     daemon_sha256="executable", seeded=3+i, peak=100+i, worst=5-i,
                     recovered=i) for i in range(3)]
        args.reports = rows
        result = summary(args)
        self.assertEqual((result["notes"], result["restarts"], result["restored"]), (6084, 18, 3))
        self.assertEqual(result["observed_recoveries"], 3)
        self.assertEqual(result["longest_catchup"], 5)
        self.assertNotIn("seconds", result["schedule"])
        for key in ("proof", "builds", "daemon_sha256", "release"):
            args.reports = [*rows[:2], dict(rows[-1], **{key: "changed"})]
            with self.assertRaises(RuntimeError):
                summary(args)
        args.reports = [*rows[:2], None]
        with self.assertRaises(RuntimeError):
            summary(args)

    def test_restart_inputs_only_count_acknowledged_values(self):
        import threading
        rpc = Mock(side_effect=[RuntimeError("lost reply"), {}])
        node = SimpleNamespace(device={"id": "sample"}, path=Path("test/state"), rpc=rpc)
        trial = Trial(node, "project", "sample", None, threading.Event())
        trial.index = 2
        values = []
        with self.assertRaises(RuntimeError):
            trial.write_sample(values)
        self.assertEqual(values, [])
        trial.write_sample(values)
        self.assertEqual(rpc.call_args.kwargs["note"]["title"], "Station 2 sample 0")
        self.assertEqual(values, [rpc.call_args.kwargs["note"]["text"]])

    def test_slow_sync_diagnostics_exclude_peer_and_project_details(self):
        data = dict(time=100, links={
            "x": dict(project="test", pulling_since=82, error="sensitive", last_pull_ms=80, reconnects=3),
            "y": dict(project="test", pulling_since=110, error=None, last_pull_ms=5),
            "z": dict(project="test", endpoint="private"),
            "q": dict(project="other", pulling_since=1, error="t", last_pull_ms=10000, reconnects=9),
        })
        self.assertEqual(sync_sample(data, "test"), dict(contacts=3, pulling=2, busy_seconds=18,
                                                         longest_last_ms=80, failed=1, reconnects=3))
        self.assertEqual(sync_sample(data, "missing"), dict(contacts=0, pulling=0, busy_seconds=0,
                                                            longest_last_ms=0, failed=0, reconnects=0))

    def test_restart_checks_daemon_before_launch_and_after_recovery(self):
        with tempfile.TemporaryDirectory(prefix="kr-build-") as tmp:
            root = Path(tmp)
            daemon = root / "daemon"
            daemon.write_bytes(b"first")
            launch = Mock()
            node = SimpleNamespace(command=[daemon],device={"id":"fixture"},path=root/"state",start=launch)
            trial = Trial(node,"project","fixture",None,None)
            trial.check_daemon({"release":"0.1.2"})
            self.assertEqual(set(trial.build),{"release","daemon_sha256"})
            with self.assertRaises(RuntimeError):
                trial.check_daemon({"release":"0.1.1"})
            daemon.write_bytes(b"other")
            with self.assertRaises(RuntimeError):
                trial.restart()
            launch.assert_not_called()
            daemon.write_bytes(b"first")
            trial.state = lambda: {"release":"0.1.2"}
            trial.restart()
            launch.assert_called_once()
            trial.state = lambda: {"release":"0.1.1"}
            with self.assertRaises(RuntimeError):
                trial.restart()

    def test_concurrent_receipts_are_complete_lines_even_when_unbuffered(self):
        class Capture:
            def __init__(self):
                self.writes = []

            def write(self, text):
                self.writes.append(text)
                return len(text)

            def flush(self):
                pass

        capture = Capture()
        with contextlib.redirect_stdout(capture), ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(lambda i: output(index=i, phase="status", text="two\nlines"), range(128)))
        self.assertEqual(len(capture.writes), 128)
        self.assertTrue(all(line.endswith("\n") and line.count("\n") == 1 for line in capture.writes))
        self.assertCountEqual([json.loads(line) for line in capture.writes],
                              [dict(index=i, phase="status", text="two\nlines") for i in range(128)])

    def test_writer_receipts_detect_omissions_and_substitutions(self):
        notes = [(f"{i}-{j}", dict(title=f"Station {i} sample {j}", text=f"{i*2+j:064x}"))
                 for i in range(3) for j in range(2)]
        reference = writer_digests(notes, 3, 2)
        self.assertEqual(writer_digests(reversed(notes), 3, 2), reference)
        for bad in [notes[:-1], notes[:-1] + [notes[0]], notes + [notes[0]],
                    [("x", dict(title="Station 3 sample 0", text="a"*64))] + notes[1:]]:
            with self.assertRaises(RuntimeError):
                writer_digests(bad, 3, 2)
        notes[3][1]["text"] = "a" * 64
        updated = writer_digests(notes, 3, 2)
        self.assertEqual(updated[0], reference[0])
        self.assertNotEqual(updated[1], reference[1])
        self.assertEqual(updated[2], reference[2])

    def test_card_has_only_public_fields(self):
        device = dict(id="a"*64, encryption="b"*64, endpoint="c"*64)
        self.assertEqual(parse_card(card(device)), device)
        for bad in (dict(device, token="secret"), dict(device, endpoint="?"), {"id": "123"}):
            with self.assertRaises(RuntimeError):
                parse_card(card(bad))

    def test_invitation_is_bound_to_owner_and_files_are_bounded(self):
        with tempfile.TemporaryDirectory(prefix="kr-join-test-") as tmp:
            file = Path(tmp)/"trial.invite"
            expected = "a"*64
            packet = dict(owner=expected, invite="sealed", ticket="address")
            file.write_text(json.dumps(packet))
            self.assertEqual(open_package(file, expected), packet)
            with self.assertRaises(RuntimeError):
                open_package(file, "b"*64)
            link = Path(tmp)/"link"
            link.symlink_to(file)
            with self.assertRaises(RuntimeError):
                open_package(link, expected)
            file.write_text(json.dumps(dict(packet, path="/tmp")))
            with self.assertRaises(RuntimeError):
                open_package(file, expected)
            file.write_bytes(b" "*(1024*1024+1))
            with self.assertRaises(RuntimeError):
                open_package(file, expected)


async def interactive(binary, team=False):
    """Feed exactly the same lines a test owner and two peers would exchange."""
    children = []
    async def start(role, *extra):
        script = Path(__file__).resolve().with_name("team_trial.py" if team else "fleet_soak.py")
        options = ["--deadline","360"] if team else [
            "--seconds","24","--interval","1","--disrupt-every","6","--deadline","80"]
        child = await asyncio.create_subprocess_exec(
            sys.executable, "-B", str(script), role, "--loopback", "--binary", str(binary), *options, *extra,
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE)
        children.append(child)
        return child

    async def line(child, first):
        raw = (await child.stdout.readline()).decode().strip()
        require(raw.startswith(first), f"Expected prompt {first}")
        return raw[len(first):].strip()

    async def answer(child, text):
        child.stdin.write(text.encode()+b"\n")
        await child.stdin.drain()

    async def finish(child):
        report = None
        async for raw in child.stdout:
            value = json.loads(raw)
            if value.get("result") == "passed":
                report = value
        require(await child.wait() == 0 and report is not None, "Trial did not finish normally")
        require(report.get("local_rehearsal") is True, "Local run reported a real network trial")
        if team:
            require(report["original_reproduced"] is True, "The original boarding test did not run")
            return report
        require(report["notes"] == 72 and report["restarts"] == 4 and report["restored"]
                and report["verified_writers"] == 3 and report["writes_per_participant"] == 24,
                "Missing decision, interruption or restore")
        return report

    try:
        owner = await start("owner")
        if team:
            await line(owner, "Peer 1 validates")
        fingerprint = await line(owner, "Owner fingerprint (verify on each peer)")
        peers = {}
        for index in [1, 2]:
            await line(owner, f"Paste public card for peer {index}")
            options = ["--role", "validator" if index==1 else "reviewer"] if team else []
            peer = await start("peer", "--owner-id", fingerprint, *options)
            key = await line(peer, "Test device fingerprint")
            await line(peer, "Send only this public card")
            token = await line(peer, "")
            require(parse_card(token)["id"] == key, "Public key differs from test card")
            await answer(owner, token)
            require(await line(owner, f"Peer {index} fingerprint") == key, "Wrong peer selected")
            peers[key] = peer
        for _ in range(2):
            transfer = Path(await line(owner, "Transfer only this invitation to the named peer"))
            peer = peers.pop(transfer.stem)
            await line(peer, "Enter the local path")
            await answer(peer, str(transfer))
        reports = await asyncio.gather(*(finish(child) for child in children))
        require(len({r["run"] for r in reports}) == 1 and {r["index"] for r in reports} == {0,1,2},
                "Unexpected roster")
        if team:
            require({r["role"] for r in reports} == {"author","validator","reviewer"}, "Missing role")
            print("Verified team handoff in three local terminals. Each VM reproduced the boarding failure.")
            return
        require(len({r["decisions_sha256"] for r in reports}) == 1, "Different restored contents")
        print("Verified three local CLI sessions, two manual invitations, 72 decisions, 12 restarts and three restores.")
    finally:
        for child in children:
            if child.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    child.terminate()
        await asyncio.gather(*(p.wait() for p in children))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="Also run three local sessions with this trusted kithraild")
    parser.add_argument("--team",action="store_true",help="Run the VM handoff preflight with three local profiles")
    args = parser.parse_args()
    if args.team and not args.binary:
        parser.error("--team needs --binary")
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(TestInputs)
    if not unittest.TextTestRunner().run(suite).wasSuccessful():
        raise SystemExit(1)
    if args.binary:
        asyncio.run(asyncio.wait_for(interactive(args.binary.resolve(strict=True), args.team), 1200 if args.team else 310))
