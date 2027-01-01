"""Test cloud model enrollment against a networkless Linux App Server fixture.

Requires a reviewed Linux daemon, VM helper, peer bridge and guest image.
The host exchanges control messages only. No real provider or nested work runs.
"""
import argparse
import json
from pathlib import Path
import secrets
import stat
import string
import tempfile
import time

from verify_peer_os import Linux, check, confirm, launch, read_binary

ACCOUNT = "codex-included"
SOURCE = {"provider": "codex", "account": ACCOUNT}
MODELS = ["one", "three", "two"]


def reply():
    # Synthetic profile data is created afresh for each emulated model.
    def word():
        return "".join(secrets.choice(string.ascii_lowercase) for _ in range(7)).capitalize()

    avatar = dict(version=1, face="angular", eyes="focused", hair="bob", expression="smile",
                  skin="honey", hair_color="teal", eye_color="lime", accent="blue",
                  outfit="jacket", accessory="headset")
    profile = dict(first_name=word(), last_name=word(), presentation="neutral",
                   personality="curious", avatar=avatar)

    def event(method, **values):
        return dict(method=method, params=dict(threadId="test", turnId="intro", **values))

    def counts(out):
        return event("thread/tokenUsage/updated", tokenUsage=dict(total=dict(inputTokens=20, outputTokens=out)))

    messages = [
        dict(id=5, result=dict(turn=dict(id="intro"))),
        counts(2), counts(6), counts(6),
        event("item/completed", item=dict(type="agentMessage", text=json.dumps(profile))),
        event("turn/completed", turn=dict(id="intro", status="completed")),
    ]
    return b"".join(json.dumps(row).encode() + b"\n" for row in messages)


def fixture(args, overlay, manifest, initrd):
    regular = stat.S_IFREG | 0o755
    source = Path(__file__).with_name("guest-provider-test.sh")
    overlay.write("usr/bin/codex", source.read_bytes(), regular)
    if args.concurrency:
        overlay.write(".test-provider-slots", b"1")
    for model in MODELS:
        overlay.write(".reply-" + model, reply())
    # Enrollment verifies the installed base image and helper. No deployment
    # tool layer is needed. This test never asks to start a project task.
    overlay.write("sbin/kithrail-vm", read_binary(args.helper), regular)
    for folder in ("var", "var/lib", "var/lib/kithrail", "var/lib/kithrail/image"):
        overlay.write(folder, mode=stat.S_IFDIR | 0o755)
    directory = "var/lib/kithrail/image/"
    base = {k: manifest[k] for k in ("version", "arch", "kernel_sha256", "initrd_sha256")}
    overlay.write(directory + "image.json", json.dumps(base).encode())
    overlay.write(directory + "kernel", (args.image / "kernel").read_bytes())
    overlay.write(directory + "initramfs.gz", initrd)


def account(node):
    return node.rpc("account", account=ACCOUNT)


def enroll(node, first, cap=2):
    if first:
        project = node.rpc("create", spec=dict(version=1, name="Test", vision="project-content",
                                              allowed_providers=["codex"], publish=False))["project"]
    else:
        # The second project has embedded inputs but no capacity for another
        # introduction. Reuse approved profiles without sending trial content.
        project = node.rpc("create_team_example", providers=["codex"])["project"]
        trial = node.rpc("status", project=project)
        check(trial["example"] and trial["view"]["paused"] and trial["replicated_input"]
              and not trial["validation"] and not trial["view"]["spec"]["publish"],
              "Trial must start paused, with no validation or GitHub grants")
    spec = node.rpc("status", project=project)["spec_hash"]
    catalog = node.rpc("provider_models", source=SOURCE)
    check(catalog["offer"]["eligible"] == MODELS, "Unexpected catalog or pagination")
    check(catalog["introductions"] == (MODELS if first else []), "Incorrect introduction count")
    options = dict(source=SOURCE, approved_catalog=catalog["offer"]["fingerprint"],
                   approved_spec=spec, approved_payment=catalog["payment_revision"],
                   skills=["plan"] if first else ["assist"])
    if first:
        options.update(included_limit=cap, included_hours=24, overages_disabled=True)
        try:
            node.rpc("setup_provider", project=project, options=dict(options, approved_catalog="0"*64))
        except RuntimeError as error:
            check("availability changed" in str(error), "Wrong reason for rejecting stale list")
        else:
            raise AssertionError("Accepted stale model list")
        check(not confirm(node)["bindings"] and not account(node)["authorization"], "Partial enrollment")
    node.rpc("setup_provider", project=project, options=options)
    if not first:
        paused = node.rpc("status", project=project)
        check(paused["view"]["paused"] and not paused["jobs"] and not paused["view"]["tasks"],
              "Assigning models started a paused exercise")
    node.rpc("pause", project=project, paused=False)
    return project


def verify_profiles(agents):
    for agent in agents.values():
        check(agent["profile"]["personality"] == "curious", "Lost the worker's chosen personality")
        parts = agent["profile"]["name"].split(" ")
        check(len(parts) == 2 and all(part.isalpha() and len(part) == 7 for part in parts),
              "The agent did not retain its generated first and last name")


def wait_for(node, project, count, *, denial=False):
    deadline = time.monotonic() + 220
    previous = None
    while time.monotonic() < deadline:
        data = node.rpc("status", project=project)
        view = data["view"]
        check(not view["tasks"] and len(view["objectives"]) == int(data["example"])
              and not any(o["planned"] for o in view["objectives"].values()), "Unexpected task")
        check(ACCOUNT not in json.dumps(view), "Account alias in project data")
        check("offline-test-workspace" not in json.dumps(data) and "offline-test-user" not in json.dumps(data),
              "Provider account identifiers leaked outside the adapter")
        usage = data["account_usage"][ACCOUNT]
        reading = usage["subscription"]["status"]
        check(reading["secondary"] == 35, "Secondary window missing")
        check(len(reading["additional"]) == 1 and reading["additional"][0]["minutes"] == 60,
              "Model-specific allowance missing")
        meter = reading["additional"][0]
        agents = view["agents"]
        check(len(agents) <= count, "More agents than expected")
        # Calls belong to the account. A new project's signed profiles can
        # still be arriving after all the introductions have settled.
        verify_profiles(agents)
        progress = (len(agents), reading["primary"], meter["used"], usage["tokens"]["calls"], data["blocked"])
        if progress != previous:
            print("Agents, primary usage, model usage, calls, blocked", progress, flush=True)
            previous = progress
        if len(agents) == count and not data["jobs"] and (not denial or not reading["included"]):
            if denial:
                check(reading["primary"] == 0 and meter["used"] == 100
                      and meter["resets_at"] < reading["resets_at"] and not usage["directed"],
                      "A model-specific denial did not stop the account")
            else:
                check(meter["used"] == 21 and reading["included"], "Scheduled reset was not rechecked")
            return agents
        time.sleep(.5)
    raise RuntimeError(f"Timed out after {previous}")


def watch_usage(node, project):
    # This reads the local projection only. The background watcher must
    # collect the changed percentage without another generation or catalog.
    deadline = time.monotonic() + 145
    while time.monotonic() < deadline:
        data = node.rpc("status", project=project)
        usage = data["account_usage"][ACCOUNT]
        check(not data["jobs"] and len(data["view"]["agents"]) == 2
              and usage["tokens"]["calls"] == 2, "Call cap exceeded while polling")
        reading = usage["subscription"]["status"]
        if usage["fresh"] and reading["included"] and reading["primary"] == 27:
            print("Background read updated the percentage at the local cap", flush=True)
            return
        time.sleep(1)
    raise RuntimeError("No account refresh after second introduction")


def totals(node, count):
    status = account(node)
    ledger = status["allowance"]
    check(ledger["spent"] == count and not ledger["outstanding"], "Wrong settled call count")
    check(ledger["cap_micros"] == ledger["billed_micros"] == 0, "Unexpected spending")
    tokens = status["usage"]["tokens"]
    check((tokens["calls"], tokens["input"], tokens["output"], tokens["unreported"])
          == (count, 20*count, 6*count, 0), "Repeated or lost tokens")
    check(len(status["model_usage"]) == count, "Missing per-model counters")
    return status


def prepare(node):
    check(node.receive(b"R") == b"ready", "Test daemon failed to start")
    original = confirm(node)
    # These limits are for the 192 MiB RAM disk inside the emulator.
    limits = original["resource_limits"]
    limits["max_cache_mib"] = 16
    limits["guest"].update(disk_mib=64, min_free_mib=32, memory_mib=256, cores=1)
    settings = original["contribution"]
    node.rpc("contribute", settings=settings, limits=limits, expected=original["limits_hash"])
    return settings


def exercise(node):
    settings = prepare(node)
    project = enroll(node, True)
    check(len(account(node)["models"]) == 3 and not account(node)["usage"]["tokens"]["calls"],
          "Discovery or consent generated text")
    settings.update(enabled=True, min_free_mib=128, slots=1, headless=True)
    # The device limit must win even when the provider could run three.
    settings["provider_slots"]["codex"] = 3
    node.rpc("contribute", settings=settings)
    wait_for(node, project, 1, denial=True)
    totals(node, 1)
    # Nothing here renews a grant or touches the provider. The scheduled reset
    # permits the second introduction only after a fresh permission check.
    wait_for(node, project, 2)
    watch_usage(node, project)
    limited = totals(node, 2)
    check(not limited["remaining"]["units"] and limited["allowance"]["capacity"] == 2,
          "Reset incorrectly extended the local budget")
    # A simulated owner action explicitly raises this one limit by one call.
    allowance = limited["allowance"]
    node.rpc("authorize_provider", source=SOURCE, payment=limited["authorization"]["payment"],
             allowance=dict(allowance, capacity=3, spent=0))
    agents = wait_for(node, project, 3)
    settled = totals(node, 3)
    check(all(a["capabilities"] == ["plan"] for a in agents.values()), "Wrong first role")
    check(sorted(a["model"] for a in agents.values()) == MODELS, "Wrong model identities")
    node.send(b"B")
    check(node.receive(b"R") == b"restarted", "Restart failed")
    second = enroll(node, False)
    peers = wait_for(node, second, 3)
    check(peers.keys() == agents.keys() and all(
        peer["profile"] == agents[key]["profile"] and peer["capabilities"] == ["assist"]
        for key, peer in peers.items()), "Restart changed a profile or widened a grant")
    check(totals(node, 3)["model_usage"] == settled["model_usage"], "Repeated an introduction")
    node.rpc("withdraw", account=ACCOUNT)
    check(not totals(node, 3)["models"], "Account still assigned")
    # The fixture permanently refuses every subsequent protocol call after
    # an unknown command (including a reset redemption) or duplicate turn.
    final = node.rpc("provider_models", source=SOURCE)
    check(not final["authorized"] and final["introductions"] == MODELS
          and final["requires_enrollment"] == MODELS, "Withdrawn identities can be reused")
    retired = node.rpc("status", project=project)["view"]["retired_agents"]
    check(set(agents).issubset(retired), "Account withdrawal did not retire the prior workers")
    check(not totals(node, 3)["authorization"], "Read operation restored a grant")
    print(json.dumps(dict(models=3, projects=2, calls=3, tokens=78,
                          automatic_reset_redemptions=0, external_accounts=0, result="passed")))


def concurrency(node):
    settings = prepare(node)
    project = enroll(node, True, cap=4)
    before = node.rpc("status", project=project)
    check(settings["provider_slots"] == dict(local=1, codex=1, claude=1, cursor=1),
          "Expected conservative defaults")
    settings.update(enabled=True, min_free_mib=128, slots=4, headless=True)
    settings["provider_slots"].update(codex=2, claude=3)
    node.rpc("contribute", settings=settings, expected=before["limits_hash"])
    end = time.monotonic() + 150
    lowered = False
    peak = 0
    while time.monotonic() < end:
        data = node.rpc("status", project=project)
        jobs = data["jobs"]
        check(len(jobs) <= 2 and all(j["provider"] == "codex" for j in jobs),
              "Unexpected provider or excess active jobs")
        holds = data["accounts"][ACCOUNT]["outstanding"]
        check(len(holds) <= 2, "Too many concurrent provider calls")
        peak = max(peak, len(holds))
        if not lowered and len(holds) == 2:
            check(len(jobs) == 2 and len({j["agent"] for j in jobs}) == 2,
                  "Two requests used the same agent")
            settings["provider_slots"]["codex"] = 1
            node.rpc("contribute", settings=settings, expected=data["limits_hash"])
            lowered = True
            print("Lowered provider limit with two outstanding calls", flush=True)
        if len(data["view"]["agents"]) == 3 and not jobs:
            break
        time.sleep(.2)
    else:
        raise RuntimeError("Capped introductions did not finish")
    check(peak == 2 and lowered, "Two models never ran together")
    totals(node, 3)
    node.send(b"B")
    check(node.receive(b"R") == b"restarted", "Restart failed")
    latest = node.rpc("status", project=project)
    check(latest["contribution"]["provider_slots"] == settings["provider_slots"]
          and latest["contribution"]["slots"] == 4, "Lost saved limits")
    check(len(latest["view"]["agents"]) == 3, "Lost model profiles")
    verify_profiles(latest["view"]["agents"])
    totals(node, 3)
    print(json.dumps(dict(models=3, device_slots=4, peak=peak, final_limit=1, calls=3,
                          external_accounts=0, result="passed")))


def run(args, trial):
    with tempfile.TemporaryDirectory(prefix="kr-account-") as folder:
        tmp = Path(folder).resolve()
        proc = launch(args, tmp, 32001, 32002, prepare=lambda *parts: fixture(args, *parts))
        node = Linux(proc, None, 32001)
        try:
            trial(node)
        except BaseException:
            log = tmp / "console.log"
            if log.exists():
                print(log.read_bytes()[-1200:].decode(errors="replace"))
            raise
        finally:
            node.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("cache", "linux", "bridge", "helper", "image"):
        parser.add_argument("--" + option, type=lambda p: Path(p).resolve(strict=True), required=True)
    args = parser.parse_args()
    args.skew = 0
    args.concurrency = False
    run(args, exercise)
    args.concurrency = True
    run(args, concurrency)


if __name__ == "__main__":
    main()
