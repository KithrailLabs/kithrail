"""Check an offline, local calibration report against the source catalog.

Recomputes score totals and adoption holds. It cannot prove the authenticity
of the originating machine or substitute for running the isolated workers.
"""

import argparse
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CATALOG = ROOT / "crates" / "inference" / "catalog.json"
if not CATALOG.exists() and not (ROOT / "Cargo.toml").exists():
    # The private app bundle carries the signed catalog beside the guides.
    CATALOG = ROOT / "catalog.json"
SKILLS = ("implement", "plan", "review", "classify", "assist", "geometry")
OUTCOMES = {"pass", "miss", "invalid", "unsafe_approval"}


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def natural(value):
    return type(value) is int and 0 <= value <= 2**64 - 1


def verify(rows, catalog, *, accelerator=None):
    check(len(rows) >= 3, "incomplete calibration")
    first, last = rows[0], rows[-1]
    accelerated = accelerator is not None
    check(first["threads"] == 2 and first["gpu"] is accelerated, "unexpected inference backend")
    check(natural(last["agents_enabled"]) and last["agents_enabled"] == 0, "unexpected activation")
    if accelerated:
        check(first["kind"] == "accelerator_start" and last["kind"] == "accelerator_finish",
              "not an accelerator comparison")
        check(accelerator in ("metal", "cuda") and first["backend"] == accelerator,
              "wrong accelerator")
        check(natural(first["inter_prompt_ms"]) and first["inter_prompt_ms"] == 750 and
              natural(first["clear_samples"]) and first["clear_samples"] == 3,
              "unexpected accelerator pacing")
        worker = first["worker_blake3"]
        check(len(worker) == 64 and bytes.fromhex(worker).hex() == worker and
              worker == last["worker_blake3"], "missing or changed accelerator worker")
        check(all(natural(first[k]) and first[k] > 0 for k in ("cores", "total_mib")) and
              (first["gpu_limit"], first["cpu_limit"], first["min_free_mib"]) == (85, 85, 1024),
              "unexpected hardware or resource limits")
        check(natural(last["records_imported"]) and last["records_imported"] == 0 and
              "before" not in first and "after" not in last, "unexpected accelerator score import")
    else:
        check(first["kind"] == "start" and last["kind"] == "finish", "bad report boundaries")
        check(last["verified_restart"] is True, "missing restart check")
        total, free = first.get("total_mib"), first.get("free_mib")
        check(natural(total) and natural(free) and 0 < free <= total, "invalid initial memory sample")
        budget = first["before"].get("memory_mib")
        check(natural(budget) and budget <= total, "invalid model memory budget")
    check(len(first["suite"]) == 64 and bytes.fromhex(first["suite"]).hex() == first["suite"], "bad suite")
    check(all(natural(r["elapsed_ms"]) for r in rows), "missing elapsed time")
    check(all(a["elapsed_ms"] <= b["elapsed_ms"] for a, b in zip(rows, rows[1:])), "unordered samples")
    resume = first.get("case_resume", False)
    check(type(resume) is bool, "invalid resume format")
    cursor, interruptions, saved = 1, 0, 0
    results, held = {}, set()
    for model in sorted(catalog, key=lambda m: m["bytes"]):
        name = model["name"]
        check(name not in results, "repeated model")
        totals = dict(skills={}, unsafe=0, invalid=0, peak_mib=0, input_tokens=0,
                      output_tokens=0, millis=0, load_ms=0, wall_ms=0)
        for skill in SKILLS:
            kept, stalled, load = [], 0, 0
            prior = rows[cursor-1]["elapsed_ms"]
            for attempt in range(1, 9 if resume else 4):
                row = rows[cursor]
                cursor += 1
                check(natural(row["attempt"]) and
                      (row["model"], row["skill"], row["attempt"]) == (name, skill, attempt),
                      "missing or reordered trial")
                if resume:
                    check(natural(row["load_ms"]) and row["load_ms"] >= load, "partial model loading omitted")
                    load = row["load_ms"]
                    if accelerated:
                        check(all(natural(row["start_"+k+"_pct"]) and
                                  row["start_"+k+"_pct"] < first[k+"_limit"] for k in ("gpu","cpu")) and
                              natural(row["start_free_mib"]) and
                              row["start_free_mib"] >= first["min_free_mib"] + model["ram_mib"],
                              "resource limit before accelerator resume")
                if row["kind"] == "measure":
                    break
                check(row["kind"] == "interrupted" and row["reason"], "unexpected sample")
                if resume:
                    retained = row.get("retained")
                    check(type(retained) is list and len(retained)<6 and retained[:len(kept)] == kept and
                          all(case in OUTCOMES for case in retained), "lost or rewritten answer")
                    stalled = stalled+1 if retained == kept else 0
                    check(stalled < 3, "restarted a stalled case too often")
                    saved += len(retained)-len(kept)
                    kept = retained
                else:
                    check("retained" not in row, "unexpected partial result in legacy report")
                interruptions += 1
            else:
                raise ValueError("no completed measurement")
            check((row["weights"], row["license"], row["file_bytes"]) ==
                  (model["sha256"], model["license"], model["bytes"]), "catalog mismatch")
            check(row.get("backend", "cpu") == (accelerator or "cpu"), "worker backend mismatch")
            if accelerated:
                check(all(natural(row["start_"+k+"_pct"]) and
                          row["start_"+k+"_pct"] < first[k+"_limit"] for k in ("gpu", "cpu")),
                      "missing or high initial utilization")
                check(natural(row["start_free_mib"]) and
                      row["start_free_mib"] >= first["min_free_mib"] + model["ram_mib"],
                      "missing or insufficient working memory")
            score = row["score"]
            cases = score["cases"]
            check(isinstance(cases, list) and len(cases) == 6 and all(c in OUTCOMES for c in cases), "invalid case list")
            check(cases[:len(kept)] == kept, "a completed answer changed on restart")
            unsafe = cases.count("unsafe_approval")
            passes = cases.count("pass")
            check(not unsafe or (skill == "review" and "unsafe_approval" not in cases[1::2]),
                  "invalid unsafe approval")
            check(natural(score["correct"]) and score["correct"] == passes and score["unsafe_approval"] is bool(unsafe),
                  "incorrect score")
            check(row["adequate"] is (passes >= 5 and not unsafe), "incorrect qualification")
            check(natural(score["peak_mib"]) and natural(score["millis"]), "invalid worker metrics")
            totals["skills"][skill] = passes
            totals["unsafe"] += unsafe
            totals["invalid"] += cases.count("invalid")
            totals["peak_mib"] = max(totals["peak_mib"], score["peak_mib"])
            totals["millis"] += score["millis"]
            for key in ("input_tokens", "output_tokens", "wall_ms", "load_ms"):
                check(natural(row[key]), "invalid timing or token count")
                totals[key] += row[key]
            if accelerated:
                minimum = row["load_ms"] + score["millis"] + 5 * first["inter_prompt_ms"]
                check(minimum <= row["wall_ms"] + 2 and
                      row["wall_ms"] <= row["elapsed_ms"] - (prior if resume else rows[cursor-2]["elapsed_ms"]) + 2,
                      "accelerator measurement lacks required time")
        end = rows[cursor]
        cursor += 1
        end_kind, flag = ("compared", "unsafe_approval") if accelerated else ("completed", "held")
        check((end["kind"], end["model"]) == (end_kind, name), "missing model completion")
        check(end[flag] is bool(totals["unsafe"]), "inconsistent unsafe review count")
        if totals["unsafe"]:
            held.add(name)
        results[name] = totals
    check(cursor == len(rows) - 1, "extra measurements")
    if accelerated:
        check(natural(last["unsafe_models"]) and last["unsafe_models"] == len(held),
              "incorrect number of unsafe models")
        return {"suite": first["suite"], "elapsed_ms": last["elapsed_ms"], "interruptions": interruptions,
                "models": results, "unsafe_reviews_by": sorted(held), "accelerator": accelerator,
                "worker_blake3": worker, "records_imported": 0, "agents_enabled": 0,
                "retained_answers": saved, "inter_prompt_ms": first["inter_prompt_ms"], "clear_samples": first["clear_samples"]}
    plan = last["after"]
    check(held == set(plan["held"]) and last["held"] == len(held), "incorrect final holds")
    for phase in (first["before"], plan):
        # Selection uses the original reading and the same guest and owner reserves.
        available = phase.get("available_memory_mib")
        check(natural(phase.get("memory_mib")) and phase["memory_mib"] == budget and
              natural(available) and available == max(0, free - (total - budget)),
              "inconsistent memory at selection")
        picks = [p["model"] for p in phase["picks"]]
        check(len(set(picks)) == len(picks) and set(picks) <= set(results) - set(phase["held"]),
              "ineligible recommendation")
        check(phase["download_bytes"] == 0, "unexpected download")
    return {"suite": first["suite"], "elapsed_ms": last["elapsed_ms"], "interruptions": interruptions,
            "models": results, "held": sorted(held), "retained_answers": saved,
            "before": [p["model"] for p in first["before"]["picks"]],
            "after": [p["model"] for p in plan["picks"]]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--accelerator", choices=("metal", "cuda"), help="Check a separate accelerator comparison")
    args = parser.parse_args()
    try:
        check(0 < args.report.stat().st_size <= 1024 * 1024, "unexpected report length")
        raw = args.report.read_bytes()
        result = verify([json.loads(line) for line in raw.splitlines()],
                        json.loads(CATALOG.read_text())["value"], accelerator=args.accelerator)
        result["sha256"] = hashlib.sha256(raw).hexdigest()
        print(json.dumps(result, indent=2))
    except (ValueError, KeyError, IndexError, TypeError, OSError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
