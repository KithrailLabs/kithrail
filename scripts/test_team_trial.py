"""No accounts, subprocesses, network, model files or VM required."""
from copy import deepcopy
import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

from team_trial import approved_proposal, assess, decision_receipt, participants, verify_scope
from verify_peer_os import Linux, goal_progress, launch


class ReviewCapacity(unittest.TestCase):
    def setUp(self):
        self.queue = dict(remaining=1, eligible=0, remote_online=0, local=[])
        self.votes = {"a": {}}
        self.state = dict(gates={"c": "review"}, pending_evidence={},
                          preferred_candidates={"t": "c"}, review_queue={"c": self.queue},
                          view={"candidates": {"c": {"reviews": self.votes}}})

    def test_unavailable_reviewers_and_missing_proofs_can_recover(self):
        self.assertIsNone(approved_proposal(self.state))
        self.queue["local"] = [{"hold": None, "retry_at": 100}]
        self.assertIsNone(approved_proposal(self.state))
        self.state["gates"]["c"] = "approved"
        self.state["pending_evidence"]["c"] = ["rerun"]
        self.assertIsNone(approved_proposal(self.state))
        self.state["pending_evidence"].clear()
        self.assertEqual(approved_proposal(self.state), "c")
        self.state["gates"]["other"] = "approved"
        with self.assertRaisesRegex(RuntimeError, "Ambiguous"):
            approved_proposal(self.state)

    def test_closed_roster_can_neither_retry_a_hold_nor_break_a_split(self):
        self.queue["local"] = [{"hold": "local-only"}]
        with self.assertRaisesRegex(RuntimeError, "exhausted"):
            approved_proposal(self.state)
        self.queue["local"] = []
        self.votes["b"] = {}
        with self.assertRaisesRegex(RuntimeError, "third independent"):
            approved_proposal(self.state)
        self.state["preferred_candidates"] = {"t": "replacement"}
        self.assertIsNone(approved_proposal(self.state))


class LinuxPeer(unittest.TestCase):
    def test_retry_only_an_early_clock_stall_before_the_bridge_starts(self):
        stall = (b"tsc: Unable to calibrate against PIT\n"
                 b"tsc: Marking TSC unstable due to could not calculate TSC khz\r\n")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for bootlog, ready, retry in [(stall, [], True), (stall, [1], False),
                                          (stall + b"userspace started", [], False),
                                          (b"kernel panic", [], False)]:
                (root / "console.log").write_bytes(bootlog)
                first, second = Mock(), Mock()
                first.poll.return_value = None
                with patch("verify_peer_os.boot", side_effect=[first, second]) as boot, \
                        patch("verify_peer_os.select.select", return_value=(ready, [], [])), patch("builtins.print"):
                    self.assertIs(launch(None, root, 1, 2), second if retry else first)
                    self.assertEqual(boot.call_count, 1 + retry)
                    self.assertEqual(first.kill.called, retry)
                    self.assertEqual(first.communicate.called, retry)

    def test_close_only_tolerates_a_broken_pipe_after_reaping(self):
        for error in (BrokenPipeError(), OSError("storage failure")):
            proc = Mock()
            proc.poll.return_value = None
            proc.stdout.read.return_value = b""
            proc.stdin.close.side_effect = error
            proc.stdin.flush.side_effect = BrokenPipeError()
            node = Linux(proc, None, 0)
            with self.assertRaises(BrokenPipeError):
                node.send(b"B")
            if isinstance(error, BrokenPipeError):
                node.close()
            else:
                with self.assertRaisesRegex(OSError, "storage failure"):
                    node.close()
            proc.wait.assert_called_once_with(timeout=10)
            proc.stdout.close.assert_called_once()

    def test_remote_progress_requires_the_right_goal_and_completion(self):
        view = dict(objectives={"a": {}}, goals={"a": dict(persistent=True)})
        status = dict(phase="Awaiting integration", completed=0, tasks=1)
        state = dict(view=view, goal_status={"a": status})
        self.assertEqual(goal_progress(state, "Awaiting integration"), status)
        status["phase"] = "Completed"
        with self.assertRaisesRegex(ValueError, "progress"):
            goal_progress(state, "Completed")
        status["completed"] = 1
        self.assertEqual(goal_progress(state, "Completed"), status)
        view["goals"]["a"]["target"] = {"check": "extra"}
        with self.assertRaisesRegex(ValueError, "signed goal"):
            goal_progress(state)


class TeamScope(unittest.TestCase):
    def test_parallel_votes_follow_the_risk_and_independent_families(self):
        from verify_parallel import verify_votes
        task = dict(id="guide", work=dict(risk="high"))
        agents = {name:dict(family=family, node="review") for name, family in
                  (("one", "A"), ("two", "A"), ("three", "B"))}
        votes = {who:dict(reviewer=who, family=agent["family"], approve=True, blocking=False,
                          weight=1000) for who, agent in agents.items()}
        agents["author"] = dict(family="C", node="writer")
        result = dict(published=True, risk="high", task="guide", validator="review", authors=["author"],
                      reviews=votes, weights={key:1000 for key in votes})

        def verify(**changes):
            return verify_votes(task, {**result, **changes}, agents, "review")

        pair = {k:v for k,v in votes.items() if k != "three"}
        split = {**pair, "three":dict(votes["three"], approve=False)}
        self.assertEqual(verify(), 3)
        for invalid in [dict(reviews=pair), dict(reviews=split), dict(authors=["one"]),
                        dict(risk="routine"), dict(validator="writer"), dict(task="other"),
                        dict(reviews={**pair,"three":dict(votes["three"], family="A")}),
                        dict(weights={"three":1200})]:
            with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                verify(**invalid)
        agents["author"]["node"] = "review"
        with self.assertRaisesRegex(RuntimeError,"independent validation"):
            verify()
        agents["author"]["node"] = "writer"
        agents["three"]["family"] = votes["three"]["family"] = "A"
        with self.assertRaisesRegex(RuntimeError,"across families"):
            verify()
        agents["three"]["family"] = votes["three"]["family"] = "B"
        task["work"]["risk"] = result["risk"] = "reserved"
        with self.assertRaisesRegex(RuntimeError, "reserved"):
            verify()
        task["work"]["risk"] = result["risk"] = "routine"
        self.assertEqual(verify(reviews=pair), 2)
        self.assertEqual(verify(reviews=split), 2)
        with self.assertRaisesRegex(RuntimeError, "two approvals"):
            verify()
        split["three"]["weight"] = result["weights"]["three"] = 1001
        with self.assertRaisesRegex(RuntimeError, "Insufficient"):
            verify(reviews=split)

    def test_concurrent_writers_require_one_continuous_attempt_and_two_devices(self):
        from verify_parallel import concurrent_writes

        def writing(node, task, ident):
            agent = f"{node}-agent"
            job = dict(operation=dict(kind="implement", attempt=ident), task=task, agent=agent)
            attempt = dict(task=task, agent=agent, started=True, suspended=False, result=None)
            return dict(jobs=[job], states={task: "running"}, active_attempts={task: ident},
                        view=dict(agents={agent: dict(node=node)}, attempts={ident: attempt}))

        a = writing("owner", "notice", "attempt-a")
        b = writing("peer", "schedule", "attempt-b")
        self.assertEqual(concurrent_writes("owner", "peer", a, b, lambda: a),
                         (("notice", "attempt-a"), ("schedule", "attempt-b")))
        self.assertIsNone(concurrent_writes("owner", "peer", a, b,
                          lambda: writing("owner", "notice", "replacement")))
        self.assertIsNone(concurrent_writes("owner", "peer", a,
                          writing("peer", "notice", "attempt-b"), lambda: a))
        with self.assertRaisesRegex(RuntimeError, "distinct writer devices"):
            concurrent_writes("owner", "owner", a, b, lambda: a)

        for stale in ["remote", "claimed", "suspended", "completed", "replaced", "waiting"]:
            bad = deepcopy(b)
            record = bad["view"]["attempts"]["attempt-b"]
            if stale == "remote":
                bad["view"]["agents"]["peer-agent"]["node"] = "owner"
            elif stale == "claimed":
                record["started"] = False
            elif stale == "suspended":
                record["suspended"] = True
            elif stale == "completed":
                record["result"] = "proposal"
            elif stale == "replaced":
                bad["active_attempts"]["schedule"] = "new"
            else:
                bad["states"]["schedule"] = "ready"
            self.assertIsNone(concurrent_writes("owner", "peer", a, bad, lambda: a), stale)

    def test_parallel_notices_do_not_hide_prior_mixed_reviews(self):
        from verify_parallel import verify_reviewed_sections
        node = Mock()
        node.rpc.return_value = dict(summary="Sunrise and Moonrise both run today.")
        one = dict(task="first", reviews={}, artifact="failed")
        merged = dict(task="guide", reviews={"reviewer": {}}, artifact="approved")
        verify_reviewed_sections(node, "project", [one, merged], "first", "second")
        node.rpc.assert_not_called()
        for task in ["first", "second"]:
            reviewed = dict(one, task=task, reviews={"reviewer": {"approve": False}})
            with self.assertRaisesRegex(RuntimeError, "mixed before review"):
                verify_reviewed_sections(node, "project", [reviewed, merged], "first", "second")
        node.rpc.return_value = dict(summary="The Sunrise train runs from Alder to Birch. It ends in Cedar.")
        with self.assertRaisesRegex(RuntimeError, "mixed before review"):
            verify_reviewed_sections(node, "project", [dict(one, reviews={"a": {}})], "first", "second")
        node.rpc.return_value = dict(summary="The Sunrise train runs from Alder to Birch.")
        verify_reviewed_sections(node, "project", [dict(one, reviews={"a": {}})], "first", "second")

    def test_local_three_peer_rehearsals_require_loopback(self):
        from unittest.mock import Mock
        from verify_distributed_team import state
        node = Mock()
        local = dict(network=True, loopback_only=True, accounts=[], bindings=[],
                     view=dict(spec=dict(publish=False, allowed_providers=["local"]), tasks={}))
        node.rpc.return_value = local
        self.assertEqual(state(node, "trial"), local)
        for field in ("network", "loopback_only"):
            for value in (False, None):
                node.rpc.return_value = dict(local, **{field: value})
                with self.assertRaisesRegex(RuntimeError, "loopback-only"):
                    state(node, "trial")

    def test_receipt_requires_the_explanations_and_all_three_proofs(self):
        plan = dict(text="Plan a task", links=["task", "a"*64])
        result = dict(text="Adopted", links=["task", "winner", "b"*64],
                      evidence=["edit", "proof", "first", "second"])
        reviews = {peer:dict(reruns=[dict(proof=peer)]) for peer in ("first","second")}
        candidate = dict(task="task",artifact="edit",checks=[dict(proof="proof")],reviews=reviews)
        view = dict(candidates={"winner":candidate}, knowledge=dict(plan=plan))
        state = dict(view=view, decision_limits={})
        self.assertIsNone(decision_receipt(state, "winner"))
        view["knowledge"]["result"] = result
        receipt = decision_receipt(state,"winner")
        self.assertEqual(len(receipt),64)
        result["text"] = "Different decision"
        self.assertNotEqual(decision_receipt(state,"winner"),receipt)
        for edit in [
            lambda s:s["decision_limits"].update(plan={"status":"historical"}),
            lambda s:s["decision_limits"].update(result={"status":"provisional"}),
            lambda s:s["view"]["knowledge"]["plan"].update(text=" "),
            lambda s:s["view"]["knowledge"]["result"]["evidence"].remove("proof"),
            lambda s:s["view"]["knowledge"]["result"]["evidence"].append("proof"),
            lambda s:s["view"]["knowledge"]["result"].update(links=["task","winner","a"*64]),
            lambda s:s["view"]["knowledge"].update(extra=plan),
        ]:
            with self.subTest(edit=edit),self.assertRaises(RuntimeError):
                updated=deepcopy(state)
                edit(updated)
                decision_receipt(updated,"winner")

    def setUp(self):
        self.members = ["alpha", "bravo", "charlie"]
        self.plan = dict(members=self.members,phase="roster",version=1,work=True,run="trial")
        self.view = dict(project="trial",conflicts=[],spec=dict(publish=False,checks=["boarding"]),
                         snapshot="expected",objectives={"obj":dict(title="Boarding",revision=1)},
                         messages=[dict(channel="project",author="alpha",text=json.dumps(self.plan))])
        policy = dict(owner="alpha",publisher="alpha",allow_publish=False,
                      grants={member:dict(trusted=True,role="executor" if i else "owner",
                                          expires=int(time.time())+1800 if i else 0)
                              for i,member in enumerate(self.members)})
        self.state = dict(view=self.view,policy=policy,accounts={},bindings=[])
        self.expected = deepcopy(self.view)

    def test_locally_selected_trial_requires_the_right_signed_roster(self):
        def validate(work=True):
            return participants(self.state, "alpha", "trial", work)
        self.assertEqual(validate(), self.members)
        with self.assertRaises(RuntimeError):
            validate(False)
        self.state["policy"]["grants"]["bravo"]["role"] = "owner"
        with self.assertRaises(RuntimeError):
            validate()
        self.state["policy"]["grants"]["bravo"].update(role="executor",expires=0)
        with self.assertRaises(RuntimeError):
            validate()
        self.view["messages"][0]["author"] = "bravo"
        self.assertIsNone(validate())

    def test_each_operator_controls_the_number_and_spacing_of_rounds(self):
        agreed = dict(cycles=3,cycle=1,interval=300,restart_every=1,version=1)
        self.plan["schedule"] = agreed
        self.view["messages"][0]["text"] = json.dumps(self.plan)
        self.assertEqual(participants(self.state, "alpha", "trial", True, agreed), self.members)
        for key in ("cycle","cycles","interval","version","restart_every"):
            with self.assertRaises(RuntimeError):
                participants(self.state, "alpha", "trial", True, {**agreed, key:agreed[key]+1})

    def test_persistent_goal_must_match_the_local_exercise_even_with_different_ids(self):
        sample = deepcopy(self.expected)
        sample["objectives"] = {"local": next(iter(sample["objectives"].values()))}
        sample["goals"] = {"local": dict(persistent=True)}
        self.state["view"]["goals"] = {"obj": dict(persistent=True)}
        verify_scope(self.state, sample, "alpha")
        self.state["view"]["goals"]["obj"]["target"] = dict(check="unapproved")
        with self.assertRaises(RuntimeError):
            verify_scope(self.state, sample, "alpha")

    def test_no_change_to_test_inputs_or_local_provider_grants(self):
        verify_scope(self.state, self.expected, "alpha")
        for edit in (
            lambda s: s["view"]["spec"]["checks"].append("extra"),
            lambda s: s["view"].update(snapshot="other"),
            lambda s: s["view"]["objectives"]["obj"].update(title="edited"),
            lambda s: s["view"].update(goals={"obj": dict(persistent=True)}),
            lambda s: s["policy"].update(allow_publish=True),
            lambda s: s["bindings"].append(dict(provider="local",projects=["other"])),
            lambda s: s["bindings"].append(dict(provider="external",projects=["trial"])),
            lambda s: s["accounts"].update(paid={}),
        ):
            other = deepcopy(self.state)
            edit(other)
            with self.assertRaises(RuntimeError):
                verify_scope(other, self.expected, "alpha")

    def test_detached_preflight_never_allows_a_candidate(self):
        self.state.update(example=False,enrolled=False,replicated_input=False,
                          contribution=dict(enabled=False),jobs=[])
        for released in ({"original_reproduced":True}, {"transport_only":True}):
            verify_scope(self.state,self.expected,"alpha",released=released)
            for key,value in (("publication_order",["winner"]), ("candidates",{"winner":{}})):
                changed = deepcopy(self.state)
                changed["view"][key] = value
                with self.assertRaises(RuntimeError):
                    verify_scope(changed,self.expected,"alpha",released=released)

    def test_completed_round_survives_detach_only_at_the_agreed_revision(self):
        old, new = "1"*40, "2"*40
        self.expected["spec"]["repos"] = [dict(name="demo", revision=old)]
        self.view["spec"]["repos"] = [dict(name="demo", revision=new)]
        commit = dict(repo="demo",base=old,commit=new)
        self.view.update(publication_order=["winner"],
                         candidates={"winner":dict(adopted=[commit],published=[])})
        self.state.update(example=True,enrolled=True,replicated_input=True,states={"task":"completed"},
                          gates={"winner":"adopted"},contribution=dict(enabled=False),jobs=[])
        verify_scope(self.state, self.expected, "alpha")
        released = dict(candidate="winner",revision=new)
        with self.assertRaises(RuntimeError):
            verify_scope(self.state, self.expected, "alpha", released=released)
        self.state.update(example=False,enrolled=False,replicated_input=False)
        with self.assertRaises(RuntimeError):
            verify_scope(self.state, self.expected, "alpha")
        verify_scope(self.state, self.expected, "alpha", released=released)
        for edit in (
            lambda s: s.update(replicated_input=True),
            lambda s: s.update(enrolled=True),
            lambda s: s["contribution"].update(enabled=True),
            lambda s: s["jobs"].append("unexpected"),
            lambda s: s["view"]["spec"]["checks"].clear(),
            lambda s: s["view"]["spec"]["repos"][0].update(revision="3"*40),
            lambda s: s["view"]["publication_order"].clear(),
            lambda s: s["view"]["candidates"]["winner"]["adopted"][0].update(base="3"*40),
            lambda s: s["view"]["candidates"]["winner"]["adopted"][0].update(commit="3"*40),
            lambda s: s["view"]["candidates"]["winner"].update(published=["unexpected"]),
            lambda s: s["states"].update(task="running"),
            lambda s: s["gates"].update(winner="review"),
        ):
            other = deepcopy(self.state)
            edit(other)
            with self.assertRaises(RuntimeError):
                verify_scope(other,self.expected,"alpha",released=released)

    def test_every_voter_must_present_an_independent_rerun(self):
        proofs = {"base":None,"left":"bob","right":"carol"}
        validation = dict(problem=None)
        fields = dict(version=2, truncated=False)
        def proof(op,project,object,inspect):
            self.assertEqual((op,project,inspect),("evidence","trial",True))
            return dict(report=dict(artifact="edited",check="boarding",status=0,reviewer=proofs[object],**fields),
                        validation=validation)
        def vote(token):
            return dict(approve=True,blocking=False,evidence="Passed",reruns=[dict(proof=token,passed=True)])
        votes = dict(bob=vote("left"),carol=vote("right"))
        self.view.update(agents={key:dict(node=device) for key,device in
                                zip(["alice","bob","carol"],self.members)},
                         candidates=dict(c=dict(authors=["alice"],validator="bravo",published=False,
                                                adopted=False,checks=[dict(proof="base",passed=True)],
                                                reviews=votes,artifact="edited")))
        def receipt():
            return assess(Mock(rpc=proof),"trial",self.view,"c",self.members)
        self.assertEqual(len(receipt()),64)
        for changes in [dict(truncated=True), dict(version=1)]:
            fields.update(changes)
            with self.assertRaises(RuntimeError):
                receipt()
            fields.update(truncated=False, version=2)
        for validation in [None, {}, dict(problem="unexpected output")]:
            with self.assertRaises(RuntimeError):
                receipt()
        validation = dict(problem=None)
        for key, value in [("approve",False),("blocking",True),("evidence"," "),
                           ("reruns",[dict(proof="left",passed=True)])]:
            votes["carol"] = dict(vote("right"),**{key:value})
            with self.assertRaises(RuntimeError):
                receipt()
        votes["carol"] = vote("right")
        self.view["agents"]["carol"]["node"] = "alpha"
        with self.assertRaises(RuntimeError):
            receipt()


if __name__ == "__main__":
    unittest.main()
