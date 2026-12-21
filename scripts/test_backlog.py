import unittest
from copy import deepcopy
from unittest.mock import Mock

from verify_backlog import check_notice, verify_documents


class BacklogEvidence(unittest.TestCase):
    route = ("Sunrise", "Alder", "Birch")
    text = "The Sunrise express train leaves Alder station for Birch station."

    def setUp(self):
        vote = dict(approve=True, blocking=False, weight=1000,
                    evidence=f"Checked the departure and the destination.\n\n“{self.text}”")
        self.candidate = dict(id="winner", spec="pin", task="notice", reopened=False,
                              artifact="body", authors=["writer"],
                              reviews={r: dict(vote, reviewer=r) for r in ("a", "b")}, weights={},
                              published=True, checks=[dict(check="scope", passed=True, proof="scope")])

    def test_notice_is_bound_to_the_request(self):
        self.assertEqual(check_notice(self.route, self.text, self.candidate), 2)
        for text in ["Sunrise runs from Birch to Alder.", "Express from Alder to Birch.",
                     self.text + " Board the Moonrise.", self.text + " Cost $13.",
                     self.text + " Continue to Cedar.", self.text + " Use only supplied facts."]:
            candidate = deepcopy(self.candidate)
            for vote in candidate["reviews"].values():
                vote["evidence"] = f"Checked this result.\n\n“{text}”"
            with self.subTest(text=text), self.assertRaises(RuntimeError):
                check_notice(self.route, text, candidate)

    def test_approval_requires_two_independent_reviewers_and_honest_weights(self):
        for change in ({"approve": False}, {"weight": 5000}, {"evidence": "Good."},
                       {"blocking": True}, {"reviewer": "b"}):
            candidate = deepcopy(self.candidate)
            candidate["reviews"]["a"].update(change)
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                check_notice(self.route, self.text, candidate)
        self.candidate["authors"].append("b")
        with self.assertRaises(RuntimeError):
            check_notice(self.route, self.text, self.candidate)
        self.candidate["authors"].clear()
        with self.assertRaisesRegex(RuntimeError, "unattributed"):
            check_notice(self.route, self.text, self.candidate)

    def test_reopened_or_superseded_notices_fail_before_artifact_lookup(self):
        task = dict(id="notice", objective="job", accepted="winner")
        node = Mock()
        for change in ({"spec": "old"}, {"id": "old"}, {"reopened": True},
                       {"invalidated_by": "other"}):
            candidate = dict(self.candidate, **change)
            status = dict(spec_hash="pin", view=dict(project="rail", tasks={"notice": task},
                                                      candidates={"winner": candidate}))
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                verify_documents(node, status, {"job": self.route})
        node.rpc.assert_not_called()

    def test_scope_links_are_checked_again_after_restart(self):
        task = dict(id="notice", objective="job", accepted="winner")
        status = dict(spec_hash="pin", view=dict(project="rail", tasks={"notice":task},
                                                 candidates={"winner":self.candidate}))
        route = {"job":self.route}
        scope = dict(accepted=True, check="scope", spec="pin", artifact="body", task="notice")
        node = Mock()
        node.rpc.side_effect = [scope, dict(summary=self.text), dict(scope, spec="old")]
        self.assertEqual(verify_documents(node, status, route), 2)
        with self.assertRaisesRegex(RuntimeError, "Invalid check evidence"):
            verify_documents(node, status, route)
        status["view"]["tasks"]["copy"] = task
        with self.assertRaisesRegex(RuntimeError, "Missing or duplicate"):
            verify_documents(node, status, route)
