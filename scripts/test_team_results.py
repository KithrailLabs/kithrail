"""Check receipt aggregation and fail-closed handling of incomplete trials."""
from copy import deepcopy
import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from fleet_soak import builds_digest, encode
from team_series import digest
from verify_team_results import LOCAL, PROJECT, ROLES, records, timings, verify


def fixtures(local, work, decisions=True):
    members = [str(i)*64 for i in range(1,4)]
    output = [[],[],[]]
    chain = None
    for cycle in range(1,3):
        project = str(cycle)*32
        report = (dict(candidate="b"*64,revision="0"*40,evidence_sha256="5"*64)
                  if work else dict(original_reproduced=True))
        if work and decisions:
            report["decision_sha256"] = str(cycle)*64
        chain = digest(chain,cycle,project,members,report)
        counters = dict.fromkeys(PROJECT,0)
        calls = dict.fromkeys(LOCAL,0)
        if work:
            counters.update(objectives=1,accepted=1,review_count=2,first_pass=1,accurate_reviews=2)
            calls.update(calls=1,input=33,output=11,tokens=44)
        for i in range(3):
            output[i].append(dict(phase="cycle",cycle=cycle,index=i,run=project,project=counters.copy(),
                                  local=calls.copy(),series_sha256=chain,started_offset=(cycle-1)*10,
                                  duration_seconds=4,bytes=2300,restart_seconds=0.5 if cycle==2 else None,**report))
    for i in range(3):
        output[i].append(dict(result="passed",cycles=2,index=i,role=ROLES[i],device=members[i],
                              run=project,local_rehearsal=local,interval=10,restart_every=2,restarts=1,
                              elapsed_seconds=19,series_sha256=chain,longest_restart_seconds=0.5,
                              system="Darwin",arch="arm64",peak_bytes=2400,**report))
    return output


class TestLogs(unittest.TestCase):
    def check(self, events, local=False, kind="work", minimum=0, decisions=False, release=None, binaries=(),
              cpu=False):
        with tempfile.TemporaryDirectory(prefix="kr-results-") as d:
            paths = []
            for i, records in enumerate([sum(events, [])] if local else events):
                path = Path(d)/str(i)
                path.write_text("Operator prompt\n"+"\n".join(map(json.dumps, records))+"\n")
                paths.append(path)
            return verify(paths[::-1], kind, local, minimum, decisions, release, binaries, cpu)

    def with_builds(self, events, shared=False):
        copy = deepcopy(events)
        for i, rows in enumerate(copy):
            if i % 2 and not shared:
                rows[-1].update(system="Linux", arch="x86_64")
            for row in rows:
                row.update(release="0.1.2",daemon_sha256=hashlib.sha256(str(0 if shared else i).encode()).hexdigest())
        digest = builds_digest((rows[-1]["device"],rows[-1]) for rows in copy)
        for rows in copy:
            for row in rows:
                row["builds_sha256"] = digest
        return copy

    def test_daemon_comparison_uses_participant_index_even_with_reversed_logs(self):
        with tempfile.TemporaryDirectory(prefix="kr-builds-") as root:
            binaries = [Path(root)/str(i) for i in range(3)]
            for i, binary in enumerate(binaries):
                binary.write_bytes(str(i).encode())
            for kind in ("work", "preflight"):
                original = fixtures(False, kind=="work")
                identified = self.with_builds(original)
                self.assertFalse(self.check(identified,kind=kind)["binaries_checked"])
                checked = self.check(identified,kind=kind,binaries=binaries)
                self.assertTrue(checked["binaries_checked"])
                self.assertNotIn(root,json.dumps(checked))
                for files in (binaries[::-1], binaries[:2], binaries[:1]):
                    with self.assertRaises(RuntimeError):
                        self.check(identified,kind=kind,binaries=files)
                with self.assertRaises(RuntimeError):
                    self.check(original,kind=kind,binaries=binaries)
            shared = self.with_builds(fixtures(True,True),shared=True)
            self.assertTrue(self.check(shared,local=True,binaries=binaries[:1])["binaries_checked"])
            binaries[0].write_bytes(b"another build of the same release")
            with self.assertRaisesRegex(RuntimeError,"Participant 0"):
                self.check(shared,local=True,binaries=binaries[:1],release="0.1.2")

    def test_current_release_requires_consistent_receipts_in_every_round(self):
        for kind in ("work","preflight"):
            original = fixtures(False,kind=="work")
            self.assertIsNone(self.check(original,kind=kind)["builds_sha256"])
            with self.assertRaises(RuntimeError):
                self.check(original,kind=kind,release="0.1.2")
            current = self.with_builds(original)
            checked = self.check(current,kind=kind,release="0.1.2")
            self.assertEqual(checked["builds_sha256"],current[0][0]["builds_sha256"])
            self.assertEqual(checked["systems"][1]["daemon_sha256"],current[1][1]["daemon_sha256"])
            with self.assertRaises(RuntimeError):
                self.check(current,kind=kind,release="0.1.1")
            for change in [
                lambda a:a[1][0].pop("daemon_sha256"),
                lambda a:a[2][0].update(release="0.1.1"),
                lambda a:a[2][-1].update(system="other"),
                lambda a:a[0][-1].update(daemon_sha256="a"*64),
                lambda a:a[2][-1].update(builds_sha256="x"),
                lambda a:a[0][-1].update(release="0.1.2\n"),
                lambda a:a[1][-1].update(daemon_sha256="bad"),
                lambda a:a[1].__setitem__(-1,original[1][-1])
            ]:
                broken=deepcopy(current)
                change(broken)
                with self.subTest(kind=kind,change=change), self.assertRaises(RuntimeError):
                    self.check(broken,kind=kind)

    def test_decisions_covered_separately_from_validation(self):
        self.assertEqual(self.check(fixtures(False,True))["decision_cycles"],2)
        self.assertEqual(self.check(fixtures(False,True,False))["decision_cycles"],0)
        for kind in ["work","preflight"]:
            rows = fixtures(False,kind=="work")
            rows[1][0]["decision_sha256"] = "f"*64
            with self.assertRaises(RuntimeError):
                self.check(rows,kind=kind)
        rows = fixtures(False,True)
        rows[2][-1].pop("decision_sha256")
        with self.assertRaises(RuntimeError):
            self.check(rows)

    def test_required_history_and_measured_time(self):
        current = fixtures(False, True)
        check = self.check(current, minimum=14, decisions=True)
        self.assertEqual([s["measured_seconds"] for s in check["systems"]], [14]*3)
        with self.assertRaises(RuntimeError):
            self.check(fixtures(False, True, False), decisions=True)
        with self.assertRaises(RuntimeError):
            self.check(fixtures(False, False), kind="preflight", decisions=True)
        for rows in current:
            rows[-1]["elapsed_seconds"] = 604801
        with self.assertRaises(RuntimeError):
            self.check(current, minimum=604800)

    def test_ambiguous_receipts_and_impossible_readings(self):
        with tempfile.TemporaryDirectory(prefix="kr-results-") as d:
            log = Path(d)/"peer"
            log.write_text('{"counts":{"calls":0,"calls":1}}')
            with self.assertRaises(RuntimeError):
                list(records(log))
        for edit in [
            lambda s:s[2][-1].update(arch=""),
            lambda s:s[1][0]["project"].update(first_pass=True),
            lambda s:s[2][1].update(duration_seconds=0.1),
            lambda s:s[2][0].update(bytes=0),
        ]:
            broken = fixtures(False, True)
            edit(broken)
            with self.subTest(edit=edit), self.assertRaises(RuntimeError):
                self.check(broken)
        preflight = fixtures(False, False)
        preflight[1][0]["local"].update(tokens=17, output=17)
        with self.assertRaises(RuntimeError):
            self.check(preflight, kind="preflight")

    def network_sample(self):
        devices=[str(i)*64 for i in range(1,6)]
        members=hashlib.sha256(encode(devices).encode()).hexdigest()
        sample=[[dict(result="passed",index=i,restored=True,local_rehearsal=False,run="e"*32,
                      decisions_sha256="f"*64,device=device,system="Linux",arch="x86_64",
                      schedule=dict(protocol=2,size=5,seconds=41,interval=4,disrupt_every=7),
                      members_sha256=members,nodes=5,verified_writers=5,writes_per_participant=11,
                      notes=55,elapsed=41.2,restarts=(11+i)//7,restart_seconds=1.2,final_sync_seconds=.12,
                      peak_bytes=512,initial_bytes=100,profile_limit_bytes=4096,worst_round_lag=4)]
                for i,device in enumerate(devices)]
        return sample

    def test_full_network_receipts(self):
        sample = self.network_sample()
        devices = [rows[0]["device"] for rows in sample]
        with self.assertRaises(RuntimeError):
            self.check(sample,kind="sync",minimum=41,release="0.1.2")
        current=self.with_builds(sample)
        with tempfile.TemporaryDirectory(prefix="kr-sync-") as root:
            daemon = Path(root)/"binary"
            daemon.write_bytes(b"0")
            with self.assertRaisesRegex(RuntimeError,"Participant 1"):
                self.check(current,kind="sync",binaries=[daemon])
            shared = self.with_builds(sample,shared=True)
            self.assertTrue(self.check(shared,kind="sync",binaries=[daemon])["binaries_checked"])
        self.assertEqual(self.check(current,kind="sync",release="0.1.2")["systems"][2]["release"],"0.1.2")
        current[1][0].pop("release")
        with self.assertRaises(RuntimeError):
            self.check(current,kind="sync")
        report=self.check(sample,kind="sync",minimum=41)
        self.assertEqual((report["notes"],report["restarts"]),(55,7))
        with self.assertRaises(RuntimeError):
            self.check(sample,kind="sync",minimum=42)
        for edit in [
            dict(decisions_sha256="1"*64),dict(verified_writers=4),dict(peak_bytes=4097),
            dict(restored=False),dict(run="9"*32),dict(members_sha256="6"*64),
            dict(restarts=0),dict(writes_per_participant=10),dict(notes=54),
            dict(peak_bytes=True),dict(index=2),dict(elapsed=39),dict(device=devices[2]),
            dict(local_rehearsal=True),dict(result="failed"),dict(final_sync_seconds=float("nan")),
        ]:
            with self.subTest(edit=edit),self.assertRaises(RuntimeError):
                broken=deepcopy(sample)
                broken[1][0].update(edit)
                self.check(broken,kind="sync")
        for rows in sample:
            rows[0]["local_rehearsal"]=True
        self.assertTrue(self.check(sample,local=True,kind="sync")["local_rehearsal"])

    def test_child_cpu_must_match_the_restored_run_and_every_daemon(self):
        sample = self.with_builds(self.network_sample(), shared=True)
        row = sample[0][0]
        measure = dict(phase="local_cpu", run=row["run"], daemon_sha256=row["daemon_sha256"],
                       decisions=55, size=5, interval=4, disrupt_every=7, elapsed=50,
                       cpu_seconds=60, mean_cores=1.2, cpu_ms_per_decision=1090.909)
        with self.assertRaisesRegex(RuntimeError, "local trial"):
            self.check(sample+[[measure]], kind="sync")
        for peer in sample:
            peer[0]["local_rehearsal"] = True

        def checked(*reports, required=True):
            return self.check(sample + [list(reports)], kind="sync", local=True, cpu=required)["local_cpu"]

        self.assertIsNone(checked(required=False))
        self.assertTrue(checked(measure)["run_matched"])
        legacy = measure.copy()
        legacy.pop("run")
        legacy["cpu_ms_per_decision"] += .005  # independent rounding in older logs
        self.assertFalse(checked(legacy, required=False)["run_matched"])
        for reports in [(), (legacy,), (measure, measure)]:
            with self.assertRaises(RuntimeError):
                checked(*reports)
        for edit in (dict(run="a"*32), dict(run=None), dict(daemon_sha256="d"*64),
                     dict(size=4), dict(decisions=54), dict(interval=3), dict(disrupt_every=8),
                     dict(elapsed=41.3, mean_cores=round(60/41.3, 3)),
                     dict(cpu_seconds=True), dict(cpu_seconds=float("inf")),
                     dict(mean_cores=1.201), dict(cpu_ms_per_decision=1090.91)):
            with self.subTest(edit=edit), self.assertRaises(RuntimeError):
                checked(dict(measure, **edit), required=False)
        with self.assertRaises(RuntimeError):
            checked(dict(legacy, cpu_seconds=20), required=False)
        sample[1][0].update(daemon_sha256="c"*64)
        digest = builds_digest((p[0]["device"], p[0]) for p in sample)
        for peer in sample:
            peer[0]["builds_sha256"] = digest
        with self.assertRaisesRegex(RuntimeError, "different daemon"):
            checked(measure)
        with self.assertRaisesRegex(RuntimeError, "local sync"):
            self.check(fixtures(True, True), local=True, cpu=True)

    def test_preflight_and_live_summary(self):
        combined = self.check(fixtures(False,True))
        self.assertEqual(combined["project_totals"]["accepted"],2)
        self.assertEqual(combined["reported_tokens_per_acceptance"],132)
        self.assertEqual(combined["tokens_per_acceptance"],132)
        self.assertEqual(combined["calls_with_usage"],6)
        self.assertEqual(combined["cycles_with_missing_usage"],[])
        local = self.check(fixtures(True,False), True, "preflight")
        self.assertTrue(local["local_rehearsal"])
        self.assertIsNone(local["reported_tokens_per_acceptance"])
        self.assertIsNone(local["tokens_per_acceptance"])

    def test_a_single_missing_call_prevents_a_cost_comparison(self):
        sample = fixtures(False, True)
        sample[1][1]["local"].update(calls=2, unreported=1, interruptions=1)
        report = self.check(sample)
        self.assertEqual(report["calls_with_usage"], 6)
        self.assertEqual(report["usage_totals"]["calls"], 7)
        self.assertEqual(report["cycles_with_missing_usage"], [2])
        self.assertEqual(report["reported_tokens_per_acceptance"], 132)
        self.assertIsNone(report["tokens_per_acceptance"])
        for row in sample[1][:2]:
            row["local"].update(unreported=1, input=0, output=0, tokens=0, calls=1)
        self.assertEqual(self.check(sample)["cycles_with_missing_usage"], [1, 2])

    def test_timings_use_the_slowest_observer_per_cycle_and_every_actual_restart(self):
        sample = fixtures(False, True)
        sample[2][0]["duration_seconds"] = 9
        sample[0][1]["duration_seconds"] = 7
        sample[1][1]["restart_seconds"] = 1.5
        sample[1][-1]["longest_restart_seconds"] = 1.5
        result = self.check(sample)
        self.assertEqual(result["round_seconds"], dict(samples=2, median=8, p95=9, maximum=9))
        self.assertEqual(result["restart_seconds"], dict(samples=3, median=.5, p95=1.5, maximum=1.5))
        self.assertEqual(timings(reversed(range(1, 21)))["p95"], 19)
        self.assertIsNone(timings([]))

    def test_no_promotion_from_local_or_short_run(self):
        sample = fixtures(False,True)
        with self.assertRaises(RuntimeError):
            self.check(sample, minimum=20)
        with self.assertRaises(RuntimeError):
            self.check(sample, local=True)
        with self.assertRaises(RuntimeError):
            self.check(sample, kind="preflight")

    def test_reject_changed_incomplete_or_duplicate_evidence(self):
        sample = fixtures(False,True)
        for edit in [
            lambda s:s[0][0].update(series_sha256="0"*64),
            lambda s:s[0][1].update(evidence_sha256="2"*64),
            lambda s:s[1][1].update(restart_seconds=None),
            lambda s:s[1][1].update(started_offset=6),
            lambda s:s[1][1].update(duration_seconds=float("nan")),
            lambda s:s[1][0]["local"].update(tokens=1),
            lambda s:s[1][0]["local"].update(interruptions=1, failures=1),
            lambda s:s[1][0]["local"].update(unreported=1),
            lambda s:s[1][0]["local"].update(tokens=0, input=0, output=0),
            lambda s:s[1][0]["local"].update(calls=45),
            lambda s:s[2][1]["project"].update(regressions=1),
            lambda s:s[2][-1].update(device=s[0][-1]["device"]),
            lambda s:s[2].pop(),
            lambda s:s[2].pop(0),
            lambda s:s[2].insert(1,s[2][0]),
        ]:
            with self.subTest(edit=edit), self.assertRaises(RuntimeError):
                changed = deepcopy(sample)
                edit(changed)
                self.check(changed)


if __name__ == "__main__":
    unittest.main()
