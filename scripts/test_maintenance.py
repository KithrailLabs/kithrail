import unittest
from copy import deepcopy
from unittest.mock import Mock

from verify_maintenance import TEAM, TERMS, check_renewal, cooling_state, setup, topic


class MaintenanceTest(unittest.TestCase):
    def test_trial_supplies_a_vision_without_submitting_tasks(self):
        calls = []
        approval = "fixture"
        def rpc(op, **args):
            calls.append(op)
            if op == "status" and "project" not in args:
                return dict(network=False, accounts=[], projects=[], contribution=dict(enabled=False, slots=1))
            if op == "rewards":
                self.assertEqual(args["request"], {"action":"disable"})
            elif op == "status":
                return dict(installed=[member["model"] for member in TEAM], spec_hash="spec")
            elif op == "create":
                self.assertFalse(args["spec"]["publish"])
                self.assertEqual(args["spec"]["allowed_providers"], ["local"])
                return {"project":"p"}
            elif op == "setup_team":
                self.assertFalse(args["while_active"])
                self.assertEqual(args["roots"], {})
                self.assertTrue(args["validation"])
                self.assertEqual(sum("discover" in item["skills"] for item in args["team"]), 1)
            elif op == "renewal_window":
                self.assertEqual(args["terms"], TERMS)
                self.assertEqual(args["approval"], None if calls.count(op) == 1 else approval)
                return dict(project="p",approval=approval,terms=TERMS)
            elif op != "pause":
                self.fail(f"Unexpected authority or direct work command {op}")

        self.assertEqual(setup(Mock(rpc=rpc),False)[0],"p")
        self.assertEqual(calls.count("renewal_window"),2)
        self.assertEqual(calls[-1],"pause")

    def test_expired_or_early_authority_cannot_pass_evidence_checks(self):
        state = {"view":{"maintenance":{"prior":{},"next":{"renewal":{
            "number":1,"grant":"grant","predecessor":"prior"}}},"objectives":{"next":{"created":4600}}},
            "maintenance":{"window":{"used":1,"terms":TERMS,"revision":"grant"},
                           "progress":{"phase":"exhausted"}}}
        check_renewal(state,"prior",4600)
        cases = [
            (("view","objectives","next","created"),4599),
            (("view","maintenance","next","renewal","predecessor"),"unrelated"),
            (("view","maintenance","next","renewal","number"),2),
            (("maintenance","progress","phase"),"expired"),
            (("maintenance","window","used"),0),
            (("maintenance","window","revision"),"other"),
        ]
        for path, value in cases:
            changed = deepcopy(state)
            target = changed
            for k in path[:-1]:
                target = target[k]
            target[path[-1]] = value
            with self.subTest(path=path), self.assertRaises(RuntimeError):
                check_renewal(changed,"prior",4600)

    def test_restart_and_cooldown_compare_calls_and_accepted_evidence(self):
        state = dict(jobs=[], model_usage=[dict(calls=10)],
                     view=dict(maintenance={"a":{}}, objectives={"a":{}},
                               tasks={"a":{}}, candidates={"a":{"accepted":True}}),
                     maintenance=dict(window=dict(used=0), progress=dict(
                         remaining=1, phase="cooling_down", earliest=3600)))
        saved = deepcopy(cooling_state(state))
        self.assertEqual(cooling_state(state), saved)
        state["model_usage"][0]["calls"] = 11
        self.assertNotEqual(cooling_state(state), saved)
        state["model_usage"][0]["calls"] = 10
        state["view"]["candidates"]["a"]["accepted"] = False
        self.assertNotEqual(cooling_state(state), saved)
        state["jobs"].append({"label":"Inspecting project"})
        with self.assertRaises(RuntimeError):
            cooling_state(state)

    def test_notice_checks_cover_both_topics(self):
        self.assertEqual(topic("The Sunrise service goes from Alder to Birch."),"timetable")
        self.assertEqual(topic("Passengers with bikes at Millbrook use the rear carriage."),"bicycles")
        for bad in ("Sunrise from Birch to Alder", "Millbrook bicycles belong in the front carriage.",
                    "The Sunrise train does not run from Alder to Birch.",
                    "Bicycles at Millbrook are not allowed in the rear carriage.",
                    "The Sunrise train from Alder does not serve Birch station.",
                    "The missing notice should say Sunrise from Alder to Birch.",
                    "The Sunrise from Alder to Birch stops at Millbrook.",
                    "Sunrise departs Alder for Birch at 5pm.", "Pay a fee at Millbrook to use the rear bicycle car."):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                topic(bad)
