import unittest
from copy import deepcopy
from unittest.mock import Mock

from verify_backlog import check_notice, describe_hold, verify_call_records, verify_documents, verify_recap


class BacklogEvidence(unittest.TestCase):
    def test_recap_requires_independent_review_and_distinguishes_accepted_documents(self):
        node = Mock()
        report = dict(projects=3, total=4, attention=1, next=None, items=[
            dict(project="solo", phase="reviewer_shortage", review=dict(eligible=0, required=2), attention=True),
            dict(project="active", phase="accepted", objective="o", counts=dict(reviews=2, integrated=0)),
            dict(project="held", paused=True), dict(project="held", paused=True),
        ])
        node.rpc.return_value = report
        projects = ("solo", "active", "held")
        self.assertIs(verify_recap(node, projects, {"o"}), report)
        for field, value in [("eligible", 1), ("required", 1), ("reviews", 1), ("integrated", 1)]:
            wrong = deepcopy(report)
            if field in ("reviews", "integrated"):
                wrong["items"][1]["counts"][field] = value
            else:
                wrong["items"][0]["review"][field] = value
            node.rpc.return_value = wrong
            with self.assertRaises(RuntimeError):
                verify_recap(node, projects, {"o"})

    def test_diagnostics_stay_with_the_objective_and_escape_model_text(self):
        view = dict(attempts={"a":dict(task="n", failure=None, suspended=True)},
                    agents={"agent":dict(model="reviewer")},
                    candidates={"one":dict(task="n", checks=[], reviews={"agent":dict(
                        blocking=True, approve=False, evidence="error\n" + "Z" * 400 + "trailing")}),
                                "two":dict(task="elsewhere", checks=[], reviews={})})
        report = describe_hold(view, dict(id="n", work=dict(title="Notice"), question="check"))
        self.assertIn('"interruptions": 1', report)
        self.assertIn("reviewer", report)
        self.assertNotIn("\n", report)
        self.assertNotIn("trailing", report)
        self.assertNotIn("elsewhere", report)

    def test_outcomes_are_bound_to_role_totals_and_complete_telemetry(self):
        author = dict(activity="Implementing", calls=4, unreported=1, input=12, output=8,
                      outcomes=dict(kind="implementation", successful=1, assessed=1,
                                    per_100_calls=25, tokens_per_success=None))
        reader = dict(activity="Reviewing", calls=5, unreported=0, input=12, output=8,
                      outcomes=dict(kind="review", successful=2, assessed=2,
                                    per_100_calls=40, tokens_per_success=10))
        status = dict(model_usage=[author, reader, dict(activity="Planning")])
        verify_call_records(status, 1, 2)
        for key, changed in [("per_100_calls", 100), ("successful", 2),
                             ("tokens_per_success", 20), ("kind", "review")]:
            bad = deepcopy(status)
            bad["model_usage"][0]["outcomes"][key] = changed
            with self.subTest(change=key), self.assertRaises(RuntimeError):
                verify_call_records(bad, 1, 2)
        with self.assertRaises(RuntimeError):
            verify_call_records(status, 2, 1)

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

    def test_correction_cannot_hide_review_of_a_different_assignment(self):
        finished = dict(id="notice", objective="job", accepted="winner")
        sibling = dict(id="second", objective="next", accepted="other")
        other = deepcopy(self.candidate)
        other.update(id="other", task="second", artifact="other-body")
        text = "Moonrise runs from Birch to Cedar."
        for vote in other["reviews"].values():
            vote["evidence"] = f"Checked the other route.\n\n“{text}”"
        copy = dict(other, id="discarded", artifact="copy")
        status = dict(spec_hash="pin", view=dict(project="rail", tasks=dict(notice=finished, second=sibling),
            candidates=dict(winner=self.candidate, other=other, discarded=copy)))
        routes = dict(job=self.route, next=("Moonrise", "Birch", "Cedar"))
        node = Mock()
        def evidence():
            for task, artifact, body in [("notice","body",self.text), ("second","other-body",text)]:
                yield dict(accepted=True, check="scope", spec="pin", artifact=artifact, task=task)
                yield dict(summary=body)
            yield dict(summary=self.text.upper())
        node.rpc.side_effect = evidence()
        with self.assertRaisesRegex(RuntimeError, "different|another objective"):
            verify_documents(node, status, routes)
        copy["reviews"] = {}
        node.rpc.side_effect = evidence()
        self.assertEqual(verify_documents(node, status, routes), 4)
