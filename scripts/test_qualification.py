import unittest

from verify_qualification import SKILLS, verify


def sample():
    catalog = [{"name": "cpu", "license": "Apache-2.0", "bytes": 1, "sha256": "a" * 64}]
    rows = [dict(kind="start", suite="b" * 64, gpu=False, threads=2, elapsed_ms=0,
                 total_mib=16384, free_mib=10005,
                 before=dict(picks=[{"model": "cpu"}], held={}, download_bytes=0,
                             memory_mib=13312, available_memory_mib=6933))]
    for skill in SKILLS:
        error = skill == "review"
        cases = ["unsafe_approval" if error else "pass"] + ["pass"] * 5
        rows.append(dict(kind="measure", attempt=1, skill=skill, model="cpu",
                         license="Apache-2.0", file_bytes=1, weights="a"*64, elapsed_ms=len(rows),
                         adequate=not error, score=dict(cases=cases, correct=6-int(error),
                                                       unsafe_approval=error, peak_mib=23, millis=6),
                         input_tokens=13, output_tokens=7, wall_ms=8, load_ms=1))
    rows += [dict(kind="completed", model="cpu", elapsed_ms=7, held=True),
             dict(kind="finish", elapsed_ms=8, held=1, agents_enabled=0, verified_restart=True,
                  after=dict(picks=[], held={"cpu": "unsafe"}, download_bytes=0,
                             memory_mib=13312, available_memory_mib=6933))]
    return rows, catalog


class Calibration(unittest.TestCase):
    def test_failed_review_outweighs_five_correct_cases(self):
        summary = verify(*sample())
        self.assertEqual(summary["models"]["cpu"]["unsafe"], 1)
        self.assertEqual(summary["held"], ["cpu"])
        self.assertEqual(summary["after"], [])

    def test_unsafe_recommendations_and_mutated_reports_are_rejected(self):
        for mutation in (lambda r: r[-1]["after"]["picks"].append({"model": "cpu"}),
                         lambda r: r[0].pop("free_mib"),
                         lambda r: r[0].update(free_mib=True),
                         lambda r: r[0].update(free_mib=0),
                         lambda r: r[0].update(free_mib=16385),
                         lambda r: r[0]["before"].update(available_memory_mib=0),
                         lambda r: r[-1]["after"].update(available_memory_mib=6934),
                         lambda r: r[-1]["after"].update(memory_mib=13311),
                         lambda r: r[-1].update(verified_restart=False),
                         lambda r: r[-1]["after"].update(held={}),
                         lambda r: r[3]["score"].update(correct=6),
                         lambda r: r[3].update(adequate=True),
                         lambda r: r[4].update(weights="c"*64),
                         lambda r: r[1].update(elapsed_ms=100),
                         lambda r: r.insert(2, r[1])):
            rows, catalog = sample()
            mutation(rows)
            with self.assertRaises(ValueError):
                verify(rows, catalog)

    def test_accelerated_diagnostics_cannot_replace_cpu_qualification(self):
        rows, catalog = sample()
        catalog[0]["ram_mib"] = 2000
        rows[0].pop("before")
        rows[0].pop("free_mib")
        rows[0].update(kind="accelerator_start", gpu=True, backend="metal",
                       worker_blake3="d"*64, cores=8, total_mib=8192, gpu_limit=85,
                       cpu_limit=85, min_free_mib=1024, inter_prompt_ms=750, clear_samples=3)
        for row in rows[1:-2]:
            row.update(backend="metal", start_gpu_pct=14, start_cpu_pct=27, start_free_mib=4700,
                       wall_ms=4000, elapsed_ms=row["elapsed_ms"]*9000)
        rows[-2].update(kind="compared", elapsed_ms=55000, unsafe_approval=rows[-2].pop("held"))
        rows[-1] = dict(kind="accelerator_finish", elapsed_ms=55001, agents_enabled=0,
                        records_imported=0, unsafe_models=1, worker_blake3="d"*64)
        result = verify(rows, catalog, accelerator="metal")
        self.assertEqual(result["unsafe_reviews_by"], ["cpu"])
        self.assertNotIn("after", result)
        with self.assertRaises(ValueError):
            verify(rows, catalog)
        with self.assertRaises(ValueError):
            verify(*sample(), accelerator="metal")
        for index, bad in [(0, dict(gpu=False)), (0, dict(backend="cuda")), (0, dict(gpu_limit=100)),
                           (-1, dict(worker_blake3="e"*64)), (-1, dict(unsafe_models=0)),
                           (-1, dict(agents_enabled=1)), (-1, dict(records_imported=1)),
                           (0, dict(inter_prompt_ms=0)), (0, dict(clear_samples=1)),
                           (2, dict(wall_ms=12)), (2, dict(load_ms=1000)), (4, dict(wall_ms=10000)),
                           (2, dict(backend="cpu")), (3, dict(start_gpu_pct=None)),
                           (3, dict(start_cpu_pct=85)), (4, dict(start_free_mib=3023))]:
            changed = rows.copy()
            changed[index] = rows[index] | bad
            with self.subTest(index=index, bad=bad), self.assertRaises(ValueError):
                verify(changed, catalog, accelerator="metal")

    def test_interrupted_review_cannot_change_a_previous_unsafe_approval(self):
        rows, catalog = sample()
        rows[0]["case_resume"] = True
        review = rows[3]
        cases = review["score"]["cases"]
        review["attempt"] = 4
        review["load_ms"] = 4
        for index in range(3):
            rows.insert(3+index, dict(kind="interrupted", model="cpu", skill="review", attempt=index+1,
                                      elapsed_ms=2, reason="cpu", retained=cases[:index+1], load_ms=index+1))
        result = verify(rows,catalog)
        self.assertEqual((result["interruptions"],result["retained_answers"]),(3,3))
        self.assertEqual(result["held"],["cpu"])
        for index, bad in ((3,dict(retained=["pass"])), (4,dict(retained=[])),
                           (5,dict(retained=cases)), (5,dict(load_ms=1)), (6,dict(load_ms=2))):
            changed = rows.copy()
            changed[index] = rows[index] | bad
            with self.subTest(index=index,bad=bad), self.assertRaises(ValueError):
                verify(changed,catalog)
        for item in rows[3:6]:
            item["retained"] = []
        with self.assertRaises(ValueError):
            verify(rows,catalog)

    def test_resource_interruption_is_not_an_answer_retry(self):
        rows, catalog = sample()
        rows.insert(1, dict(kind="interrupted", model="cpu", skill="implement",
                            attempt=1, elapsed_ms=0, reason="thermal"))
        rows[2]["attempt"] = 2
        self.assertEqual(verify(rows, catalog)["interruptions"], 1)
        rows[1]["attempt"] = 2
        with self.assertRaises(ValueError):
            verify(rows, catalog)
