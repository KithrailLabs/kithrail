"""Summarize one hosted Firecracker step without copying test output."""
from hashlib import sha256
import json
import os
from pathlib import Path
import re


# Check the shell's actual selections independently, including the second
# private boot in the slot released after the controller disappeared.
COMMON = (
    "actual_private_guest actual_installation_diagnostic",
    "interruption::cancel_running_check",
    "interruption::lost_controller",
    "actual_private_guest",
    "actual_pinned_provenance actual_copy_on_write_sources actual_private_display",
)
FULL = (
    "actual_development_tools",
    "tests::executable_rust_reviewer_challenge",
    "actual_graphics_diagnostic",
    "actual_blender_diagnostic",
)
FINAL = ("tests::executable_reviewer_challenge tests::search::search_rejection_credit_handoff_and_recovery",)
MAX_BYTES = 4096


def receipt(env, raw):
    ref = env["GITHUB_REF"]
    commit = env["GITHUB_SHA"]
    run, attempt = env["GITHUB_RUN_ID"], env["GITHUB_RUN_ATTEMPT"]
    if (env["GITHUB_REPOSITORY"] != "KithrailLabs/kithrail"
            or ref not in ("refs/heads/main", "refs/heads/ci/native-builds")
            or not re.fullmatch("[0-9a-f]{40}", commit)
            or not all(re.fullmatch("[1-9][0-9]{0,19}", n) for n in (run, attempt))):
        raise ValueError("Invalid hosted build identity.")
    full = ref == "refs/heads/ci/native-builds"
    expected = COMMON + (FULL if full else ()) + FINAL
    groups = []
    result = dict(schema="kithrail.hosted-kvm.v1", repository=env["GITHUB_REPOSITORY"],
                  commit=commit, ref=ref, run_id=run, run_attempt=attempt,
                  target="x86_64-unknown-linux-gnu", image="full" if full else "display",
                  status="failed", reason="invalid_evidence", expected_groups=len(expected),
                  completed_groups=groups)
    present, outcome = env["KVM_PRESENT"], env["KVM_OUTCOME"]
    if present == "false" and outcome == "skipped" and raw == b"":
        return dict(result, status="skipped", reason="kvm_unavailable")
    if present != "true" or len(raw) > MAX_BYTES:
        return result
    for i, row in enumerate(raw.splitlines(keepends=True)):
        millis, _, names = row.partition(b" ")
        if (i >= len(expected) or names != expected[i].encode() + b"\n"
                or not re.fullmatch(rb"[0-9]{1,6}", millis)):
            return result
        groups.append(dict(tests=expected[i].split(), cleanup_ms=int(millis)))
    if outcome == "success" and len(groups) == len(expected):
        result.update(status="passed", reason="complete")
    elif outcome == "failure":
        result.update(reason="guest_step_failed")
    return result


def main():
    folder = Path(os.environ["RUNNER_TEMP"]) / "kithrail-kvm"
    with (folder / "groups").open("rb") as source:
        result = receipt(os.environ, source.read(MAX_BYTES + 1))
    data = (json.dumps(result, sort_keys=True, separators=(",", ":")) + "\n").encode()
    if len(data) > MAX_BYTES:
        raise ValueError("Oversized KVM receipt.")
    with (folder / "receipt.json").open("xb") as output:
        output.write(data)
    message = {
        "passed": "**KVM passed**. All required guest groups and cleanup checks passed.",
        "skipped": "**KVM unavailable**. No guest ran.",
        "failed": "**KVM failed**. Check the guest step and its evidence.",
    }[result["status"]]
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
        print(message, len(result["completed_groups"]), "of", result["expected_groups"],
              "groups completed.", file=summary)
        if result["status"] == "passed" and result["image"] == "full":
            print("\n**Rust checks passed** with the offline development tools and six review cases.",
                  "\n\n**3D checks passed** in Godot and Blender.", file=summary)
        print("\nReceipt SHA-256", "`" + sha256(data).hexdigest() + "`", file=summary)
    return int(result["status"] == "failed")


if __name__ == "__main__":
    raise SystemExit(main())
