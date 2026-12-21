"""Test cycle accounting and private invitations. The optional peer round-trip
uses real temporary daemons with signed, paused projects and no VM or model jobs.
"""
import argparse
from pathlib import Path
from types import SimpleNamespace
import json
import threading
import unittest

from team_trial import Team, create, rehearse, temporary
from team_series import counters, digest, next_packet, require, schedule, valid


class SeriesTest(unittest.TestCase):
    def test_packets_are_private_owner_bound_and_unambiguous(self):
        packet = dict(owner="first", invite="sealed", ticket="contact")
        def message(sender="first", to="second", cycle=3, agent=None, record=packet):
            return dict(author=sender, agent=agent, channel={"direct":to},
                        text=json.dumps(dict(previous="old", cycle=cycle, packet=record)))
        def lookup(*items):
            return next_packet(items, "first", "second", "old", 3)
        self.assertEqual(lookup(message()), packet)
        self.assertIsNone(lookup(message("other"), message(to="third"), message(agent="author")))
        for items in [[message(), message()], [message(cycle=1)], [message(record=dict(packet,owner="other"))],
                      [message(record=dict(packet,extension="unexpected"))]]:
            with self.assertRaises(RuntimeError):
                lookup(*items)

    def test_chain_and_parameters(self):
        args = SimpleNamespace(cycles=29, interval=21600, restart_every=4, max_mib=8192)
        self.assertTrue(valid(args))
        self.assertNotEqual(schedule(args, 1), schedule(args, 2))
        members = ["alpha", "beta", "gamma"]
        first = digest(None, 1, "one", members, {"result":"a"})
        second = digest(first, 2, "two", members, {"result":"b"})
        for prior, team, value in [(None,members,"b"), (first,members[::-1],"b"),(first,members,"a")]:
            self.assertNotEqual(digest(prior, 2, "two", team, {"result":value}), second)
        for wrong in [dict(interval=43201), dict(cycles=0), dict(restart_every=30), dict(max_mib=-1)]:
            self.assertFalse(valid(SimpleNamespace(**{**vars(args), **wrong})))

    def test_usage_covers_all_local_roles_and_excludes_billing(self):
        metrics = dict(objectives=1, accepted=1, first_pass=1, regressions=0, duplicate_attempts=0,
                       review_count=2, accurate_reviews=2, recovered=0)
        usage = dict(provider="local", input=11, output=5, calls=1, unreported=0,
                     interruptions=0, failures=0, millis=300)
        state = dict(metrics=metrics, accounts={}, model_usage=[usage, dict(usage, unreported=1)])
        result = counters(state)
        self.assertEqual(result["local"]["tokens"], 32)
        self.assertEqual(result["local"]["unreported"], 1)
        self.assertEqual(result["project"], metrics)
        with self.assertRaises(RuntimeError):
            counters(dict(state, accounts={"metered":1}))
        with self.assertRaises(RuntimeError):
            counters(dict(state, model_usage=[dict(usage,provider="codex")]))


class PausedTrial(Team):
    def run_cycle(self):
        self.connect()
        self.prepare()
        self.node.rpc("stop_local")
        require(not self.state()["jobs"], "Unexpected dispatch")
        return dict(transport_only=True)

    def reopen_report(self, state, report):
        require(state["view"]["paused"] and not state["view"]["candidates"]
                and not state["view"]["tasks"] and report == {"transport_only":True},
                "The paused project changed after restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--cycles", type=int, default=3)
    args = parser.parse_args()
    if args.binary:
        opts = SimpleNamespace(binary=args.binary.resolve(strict=True), cycles=args.cycles, size=3,
                               work=False, while_active=False, mode="local", interval=0,
                               restart_every=1, max_mib=512, deadline=90)
        require(valid(opts), "Invalid test limits")
        rehearse(opts, threading.Event(), prepare=temporary, create_project=create, trial=PausedTrial)
    else:
        unittest.main(argv=["test_team_series.py"])
