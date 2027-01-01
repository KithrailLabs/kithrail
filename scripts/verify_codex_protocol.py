#!/usr/bin/env python3
"""Check the installed Codex CLI contract without signing in or starting a turn.

This checks protocol declarations. The Rust loopback tests separately check
observed behavior. Neither establishes an account's eligibility for work.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
REQUESTS = frozenset("initialize account/read account/login/start account/login/cancel account/logout "
                     "account/rateLimits/read thread/start turn/start turn/interrupt model/list".split())
EVENTS = frozenset("thread/tokenUsage/updated turn/started turn/completed item/started "
                   "item/completed account/login/completed".split())
# The adapter requires the service to expose these fields. Missing values
# in a real response still require the runtime's per-request policy checks.
FIELDS = {
    "GetAccountParams": "refreshToken",
    "GetAccountResponse": "account userId",
    "GetAccountRateLimitsResponse": "accountId ordinaryUsageAllowed rateLimits rateLimitsByLimitId",
    "GetAccountRateLimitsResponse.RateLimitSnapshot":
        "limitId credits planType primary secondary rateLimitReachedType spendControlReached",
    "GetAccountRateLimitsResponse.RateLimitWindow": "resetsAt usedPercent windowDurationMins",
    "GetAccountRateLimitsResponse.CreditsSnapshot": "hasCredits unlimited",
    "ModelListParams": "cursor includeHidden limit",
    "ModelListResponse": "nextCursor data",
    "ModelListResponse.Model": "id model inputModalities hidden",
    "ThreadStartParams": "ephemeral cwd model developerInstructions config sandbox approvalPolicy baseInstructions",
    "ThreadStartResponse": "cwd model modelProvider approvalPolicy sandbox thread serviceTier",
    "ThreadStartResponse.Thread": "cwd id turns modelProvider ephemeral",
    "TurnStartParams": "threadId input approvalPolicy sandboxPolicy outputSchema summary",
    "TurnInterruptParams": "threadId turnId",
    "ThreadTokenUsageUpdatedNotification": "threadId turnId tokenUsage",
    "TurnCompletedNotification.Turn": "id status error",
}
FEATURES = frozenset("""apps computer_use browser_use browser_use_external in_app_chat hooks plugins
    shell_tool shell_snapshot unified_exec multi_agent multi_agent_v2 in_app_browser
    in_app_local_automation goals tool_suggest view_image image_generation remote_plugin
    skill_mcp_dependency_install sleep_tool daemon_auto_start mcp_connection_sharing
    skip_host_skill_discovery""".split())


def require(ok, message):
    if not ok:
        raise ValueError(message)


def methods(doc):
    return {method for item in doc["oneOf"]
            for method in item["properties"]["method"].get("enum", [])}


def variants(schema):
    return set(schema.get("enum", [])) | {v for item in schema.get("oneOf", []) for v in item.get("enum", [])}


def check_protocol(load, features):
    require(REQUESTS <= methods(load("ClientRequest")), "Required account, model or turn method missing.")
    require(EVENTS <= methods(load("ServerNotification")), "Missing required progress or completion event.")
    require(FEATURES <= features, "Unrecognized restriction switches. Review the installed version.")
    for name, names in FIELDS.items():
        doc, _, section = name.partition(".")
        schema = load("v2/"+doc)
        if section:
            schema = schema["definitions"][section]
        require(set(names.split()) <= schema["properties"].keys(), "Required fields missing from "+name)
    thread = load("v2/ThreadStartParams")["definitions"]
    turn = load("v2/TurnStartParams")["definitions"]
    require("read-only" in variants(thread["SandboxMode"]), "No read-only thread mode.")
    require("never" in variants(thread["AskForApproval"]) and "never" in variants(turn["AskForApproval"]),
            "No supported approval policy.")
    require("none" in variants(turn["ReasoningSummary"]), "No supported summary policy.")
    matches = [x["properties"] for x in turn["SandboxPolicy"]["oneOf"]
               if "readOnly" in variants(x["properties"]["type"])]
    require(len(matches) == 1 and matches[0]["networkAccess"]["type"] == "boolean",
            "Read-only turn policy cannot explicitly disable network access.")


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def probe(binary):
    """Run only version, feature inventory and local schema export."""
    require(binary.is_absolute() and binary.is_file(), "Supply a trusted native Codex executable.")
    before = digest(binary)
    with tempfile.TemporaryDirectory(prefix="kithrail-codex-protocol-") as temp:
        base = Path(temp).resolve()
        require(not base.is_relative_to(ROOT), "Set TMPDIR outside the Core checkout.")
        home, schema = base/"empty", base/"schema"
        home.mkdir(mode=0o700)
        (home/"profile").mkdir(mode=0o700)
        env = {k: os.environ[k] for k in ("SystemRoot", "WINDIR") if k in os.environ}
        env.update(HOME=str(home), USERPROFILE=str(home), CODEX_HOME=str(home/"profile"),
                   TMPDIR=temp, TEMP=temp, TMP=temp, XDG_CONFIG_HOME=str(home), XDG_CACHE_HOME=str(home),
                   PATH=os.defpath, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)

        def run(*args):
            result = subprocess.run([binary, *args], cwd=base, env=env, stdin=subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=60)
            require(result.returncode == 0, "Codex CLI refused local inspection for "+args[0])
            return result.stdout.decode()

        version = run("--version").strip()
        require(re.fullmatch(r"codex-cli [0-9][a-zA-Z0-9.+-]{0,79}", version), "Unknown CLI version response.")
        available = {line.split()[0] for line in run("features", "list").splitlines() if line.strip()}
        run("app-server", "generate-json-schema", "--out", str(schema))
        files = {}

        def load(name):
            path = schema/(name+".json")
            if name not in files:
                require(not path.is_symlink() and path.is_file() and path.stat().st_size <= 8*1024*1024,
                        "Missing or invalid protocol definition "+name)
                files[name] = digest(path)
            return json.loads(path.read_bytes())

        check_protocol(load, available)
        require(before == digest(binary), "CLI changed during inspection.")
        return {"version": version, "executable_sha256": before,
                "schema_sha256": hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest(),
                "required_methods": len(REQUESTS), "required_events": len(EVENTS),
                "feature_controls": len(FEATURES), "checked_schemas": len(files),
                "schema_compatible": True, "account_tested": False, "turns_sent": 0}


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--codex", type=Path, help="Trusted installed CLI (defaults to codex on PATH)")
    cfg = args.parse_args()
    candidate = cfg.codex or shutil.which("codex")
    require(candidate, "No local Codex CLI found.")
    print(json.dumps(probe(Path(candidate).resolve()), sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        print("Codex compatibility check stopped.", error, file=sys.stderr)
        sys.exit(1)
