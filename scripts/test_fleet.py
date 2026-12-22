"""Network-free input checks or a local dress rehearsal of the file handoff."""
import argparse
import asyncio
from concurrent.futures import ThreadPoolExecutor
import contextlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from types import SimpleNamespace
from unittest.mock import Mock, patch
from fleet_soak import Trial, card, parse_card, open_package, output, require, sync_sample, writer_digests


class TestInputs(unittest.TestCase):
    def test_network_mode_is_explicit_before_starting_a_device(self):
        from soak import Node
        with (tempfile.TemporaryDirectory() as folder,
              patch("soak.subprocess.check_output", return_value=b'"temporary"') as init,
              patch("soak.subprocess.Popen") as launch,
              patch.object(Node, "rpc") as rpc):
            root = Path(folder)
            with self.assertRaises(TypeError):
                Node(root, Path("test-daemon"), "invalid")
            for options in (dict(mode=""), dict(mode=None), dict(mode="owner", port=9000)):
                with self.assertRaisesRegex(ValueError, "network mode"):
                    Node(root, Path("test-daemon"), "invalid", **options)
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
