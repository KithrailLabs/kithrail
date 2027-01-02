"""No accounts, subprocesses, network, model files or VM required."""
from copy import deepcopy
import json
import os
from pathlib import Path
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from team_trial import Team, approved_proposal, assess, decision_receipt, participants, verify_scope
from verify_peer_os import Linux, goal_progress, launch


class BaselineCapacity(unittest.TestCase):
    def setUp(self):
        self.ready = dict(
            jobs=[], blocked="Waiting for inactivity", automatic_guest_blocked="Waiting for inactivity",
            contribution=dict(enabled=True, max_cpu_percent=85, min_free_mib=1024),
            resource_limits={"guest": {"memory_mib": 512}},
            health=dict(total_mib=4096, free_mib=1536, cpu_pct=84, hot=False,
                        memory_retry_secs=0, memory_pressure=False))

    def run_trial(self, change=None, *, deadline=31, late=False, failed=False):
        self.now, self.starts = 0, []

        def wait(seconds):
            self.now += seconds

        def start(op, *, project):
            self.assertEqual((op, project), ("baseline", "exercise"))
            self.starts.append(self.now)

        def state():
            if self.starts:
                return dict(self.ready, baseline=dict(
                    failure="Interrupted" if failed else None, passed=True,
                    checks=[dict(name="boarding", status=0, output="OK", millis=1)]))
            if self.now == 14.5:
                if late:
                    self.now += 20
                if change:
                    return dict(self.ready, **change)
            return self.ready

        node = SimpleNamespace(device={"id": "fixture"}, path=Path("test"), rpc=start)
        team = Team(node, "exercise", "owner", SimpleNamespace(deadline=deadline),
                    SimpleNamespace(wait=wait))
        team.state, team.index = state, 1
        with patch("team_trial.time.monotonic", lambda: self.now), patch("team_trial.output"):
            team.baseline(True)

    def test_first_baseline_needs_continuous_capacity_under_the_same_deadline(self):
        self.run_trial()
        self.assertEqual(self.starts, [15])
        for change in (
                dict(automatic_guest_blocked="Waiting for CPU load to settle"),
                dict(automatic_guest_blocked="Contributions paused"),
                dict(health=dict(self.ready["health"], cpu_pct=85)),
                dict(health=dict(self.ready["health"], free_mib=1535)),
                dict(health={k: v for k, v in self.ready["health"].items() if k != "memory_retry_secs"}),
                dict(health=dict(self.ready["health"], memory_pressure=True)),
                dict(health=dict(self.ready["health"], memory_retry_secs=1)),
                dict(health=dict(self.ready["health"], hot=True)),
                dict(resource_limits={"guest": {"memory_mib": 513}}),
                dict(contribution=dict(self.ready["contribution"], enabled=False)),
                dict(jobs=[{}]), dict(blocked="GPU limit")):
            with self.subTest(change=change):
                self.run_trial(change)
                self.assertEqual(self.starts, [30])

    def test_deadline_or_late_capacity_never_starts_a_baseline(self):
        for deadline, late in [(15, False), (31, True)]:
            with self.assertRaisesRegex(RuntimeError, "Timed out waiting for safe VM capacity"):
                self.run_trial(deadline=deadline, late=late)
            self.assertFalse(self.starts)

    def test_interrupted_baseline_is_not_repeated(self):
        with self.assertRaisesRegex(RuntimeError, "Unexpected VM baseline result"):
            self.run_trial(failed=True)
        self.assertEqual(self.starts, [15])

    def test_hidden_guest_cooldown_is_visible_on_timeout(self):
        self.ready["automatic_guest_blocked"] = "Waiting for CPU load to settle"
        with self.assertRaisesRegex(RuntimeError, "Timed out waiting for safe VM capacity") as error:
            self.run_trial(deadline=31)
        report = json.loads("{" + str(error.exception).split(" {", 1)[1])
        self.assertEqual(report["dwell_ms"], {"cpu_wait": 31000})
        self.assertNotIn("Waiting for", str(error.exception))
        self.assertFalse(self.starts)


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

    def test_four_daemon_review_requires_distinct_operators_and_no_rewards(self):
        from verify_distributed_team import check_groups, verify_groups
        nodes = [Mock(device=dict(id=str(n)*64)) for n in range(1, 5)]
        ids = {n.device["id"] for n in nodes}
        operators = {n.device["id"]: str(i)*64 for i, n in enumerate(nodes, start=5)}
        roster = dict(operators=operators, excluded=[])
        check_groups(roster, ids)
        for invalid in (None, dict(roster, excluded=[next(iter(operators.values()))]),
                        dict(roster, operators={i:"a"*64 for i in ids}),
                        dict(roster, operators={**operators, "f"*64:"b"*64})):
            with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                check_groups(invalid, ids)
        policy = dict(public_reviews=roster, allow_publish=False)
        snapshot = dict(network=True, loopback_only=True, accounts=[], bindings=[],
                        view=dict(spec=dict(publish=False, allowed_providers=["local"]), tasks={}),
                        policy=policy, rewards={"state":"disabled"})
        for node in nodes:
            node.rpc.return_value = snapshot
        verify_groups(nodes, "trial", roster)
        for change in (dict(rewards={"state":"enabled"}), dict(policy=dict(policy, allow_publish=True)),
                       dict(policy=dict(policy, public_reviews=None))):
            nodes[-1].rpc.return_value = dict(snapshot, **change)
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                verify_groups(nodes, "trial", roster)

    def test_distributed_team_never_mixes_packaged_and_staged_binaries(self):
        from verify_distributed_team import options
        args = options(["--binary", "trusted", "--separate-operators"])
        self.assertEqual(args.binary, Path("trusted"))
        self.assertTrue(args.separate_operators)
        self.assertFalse(args.while_active)
        staged = ["--daemon", "one", "--vm", "two", "--worker", "three",
                  "--image", "four", "--weights", "five"]
        self.assertIsNone(options(staged).binary)
        for argv in ([], ["--binary", "trusted", "--weights", "other"],
                     staged[:-2], staged+["--binary", "trusted"]):
            with patch("sys.stderr"), self.subTest(argv=argv), self.assertRaises(SystemExit):
                options(argv)

    @unittest.skipUnless(os.name == "posix", "Unix profile ownership")
    def test_team_cli_isolated_from_provider_and_profile_environment(self):
        from soak import private_home
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            secrets = dict(CURSOR_API_KEY="fixture", KITHRAIL_HOME="user",
                           KITHRAIL_KEY_FILE="user", SSH_AUTH_SOCK="user", HTTPS_PROXY="user",
                           CLAUDE_CONFIG_DIR="user", CODEX_HOME="user", GIT_DIR="user")
            original = tempfile.gettempdir()
            with patch.dict(os.environ, secrets):
                with self.assertRaisesRegex(RuntimeError, "interrupted"):
                    with private_home(directory) as scratch:
                        self.assertEqual(root, scratch)
                        self.assertEqual(tempfile.gettempdir(), str(root))
                        env = os.environ.copy()
                        raise RuntimeError("interrupted")
                self.assertTrue(secrets.items() <= os.environ.items())
                self.assertEqual(tempfile.gettempdir(), original)
            self.assertFalse(set(secrets) & env.keys())
            self.assertEqual(env["GIT_TERMINAL_PROMPT"], "0")
            self.assertEqual(env["GIT_CONFIG_GLOBAL"], os.devnull)
            for name in ("HOME", "TMPDIR", "CFFIXED_USER_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"):
                self.assertTrue(Path(env[name]).is_relative_to(root))

    @unittest.skipUnless(os.name == "posix", "Unix profile ownership")
    def test_private_home_refuses_shared_storage(self):
        from soak import private_home
        with tempfile.TemporaryDirectory() as directory:
            shared = Path(directory) / "shared"
            shared.mkdir()
            shared.chmod(0o750)
            with self.assertRaisesRegex(ValueError, "owner-only"), private_home(shared):
                self.fail("A group-readable profile was accepted")

    def test_four_daemon_evidence_cannot_substitute_a_reviewer_for_the_validator(self):
        from verify_distributed_team import check_evidence
        owner, *peers = [Mock(device={"id":name}) for name in ("owner", "one", "two", "validator")]
        change = dict(published=False, adopted=False, validator="one")
        owner.rpc.return_value = dict(network=True, loopback_only=True, accounts=[], bindings=[],
             view=dict(spec=dict(publish=False, allowed_providers=["local"]), tasks={}, candidates={"c":change}))
        with self.assertRaisesRegex(RuntimeError, "validator"):
            check_evidence(owner, "trial", "c", peers[:2], peers[-1])

    def test_four_daemons_must_observe_the_exact_useful_outcome(self):
        from verify_distributed_team import check_observation
        owner = dict(owner="author", scope="scope")
        statement = dict(work="work", proposal="candidate", evidence="reruns")
        task = dict(statement, authors=["author"], verifier="validator", status="integrated",
                    reviews=[dict(device="A", approved=True), dict(device="B", approved=True)])
        result = dict(challenge="nonce", tasks=[task], findings=[])
        signed = dict(brief=owner, observer="A", version=1, result=result)

        def check(data):
            check_observation(data, owner, "A", statement, "nonce", "integrated",
                              "validator", {"A", "B"})
        check(signed)
        for changed in (dict(observer="B"), dict(brief=dict(owner, scope="other")),
                        dict(result=dict(result, challenge="old"))):
            with self.subTest(changed=changed), self.assertRaises(RuntimeError):
                check(dict(signed, **changed))
        for changed in (dict(verifier="A"), dict(authors=["B"]), dict(status="verified_proposal"),
                        dict(proposal="replaced"), dict(evidence="different"),
                        dict(reviews=[task["reviews"][0]]*2),
                        dict(reviews=[task["reviews"][0], dict(device="B", approved=False)])):
            with self.subTest(changed=changed), self.assertRaises(RuntimeError):
                check(dict(signed, result=dict(result, tasks=[dict(task, **changed)])))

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

    def test_team_roster_can_arrive_after_45_minutes_only_during_initial_enrollment(self):
        args = SimpleNamespace(mode="peer", role="validator", work=True, deadline=2400,
                               cycles=2, interval=0, restart_every=0)
        node = SimpleNamespace(device={"id": "bravo"}, path=Path("test"), mode="peer",
                               rpc=Mock(return_value="ticket"))
        self.view.update(paused=True, tasks={})
        self.state.update(jobs=[], contribution=dict(enabled=False), decision_limits={})
        team = Team(node, "trial", "alpha", args, Mock(), enrollment_end=3600)
        team.state = Mock(return_value=self.state)
        team.check_daemon = Mock()
        team.build = dict(release="0.1.16", daemon_sha256="b"*64)

        def replies(phase, *, end=None):
            if phase == "hello":
                self.assertEqual(end, 3600)
                return {m: dict(ticket="test", system="test", arch="test", **team.build) for m in self.members}
            self.assertEqual(phase, "paired")
            self.assertIsNone(end)
            return {m: dict(builds_sha256=team.builds) for m in self.members}

        team.barrier = replies
        for cycle in (1, 2):
            team.cycle = cycle
            self.plan.update(schedule=dict(version=1, cycle=cycle, cycles=2, interval=0, restart_every=0))
            self.view["messages"][0]["text"] = json.dumps(self.plan)
            with (patch("team_trial.time.monotonic", side_effect=[0, 0, 2700, 2700]),
                  patch("fleet_soak.output") as emit):
                if cycle == 1:
                    team.connect()
                    self.assertEqual(emit.call_args.kwargs["phase"], "paired")
                    self.assertEqual(team.index, 1)
                    self.assertIsNone(team.enrollment_end)
                else:
                    with self.assertRaisesRegex(RuntimeError, "Timed out waiting for team roster"):
                        team.connect()
                    emit.assert_not_called()
                    self.assertEqual(team.wait_report["through_ms"], 2400000)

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
