#!/usr/bin/env python3
"""Exercise the source dashboard against a local daemon using a disposable home.

No window is shown. The default scenario needs neither model weights nor a VM.
An offline tool cache contains npm/ and browsers/ (Playwright Chromium shell).
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from package import ROOT, frontend, run, sha


OFFLINE_CASES = ("rewards", "discovery", "providers", "farming", "supervision",
                 "recap", "focus", "safeguards", "goals", "controls")
# Additional isolated display checks. Preserve the v1 receipt's ten cases.
DISPLAY_CASES = ("workforce", "public-pickup", "fleet")


def options(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="Path to a trusted kithraild")
    parser.add_argument("--cache", type=Path,
                        help="Existing private npm/ and browsers/ cache outside the source tree")
    parser.add_argument("--fetch-tools", action="store_true",
                        help="Allow locked npm dependencies and the matching Playwright shell to download")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--scenario",
                      choices=(*OFFLINE_CASES, *DISPLAY_CASES, "guests", "coding", "self", "scheduler", "ollama", "connect"))
    mode.add_argument("--offline-suite", action="store_true",
                      help="Run ten dashboard checks with fresh profiles and cached tools. "
                           "No model, guest or login required. The last line is JSON on success.")
    parser.add_argument("--ollama-library", type=Path, help="Explicit read-only test library for the Ollama scenario")
    parser.add_argument("--ollama-tag", help="Exact local model:tag for the Ollama scenario")
    parser.add_argument("--approved-sha256", help="Weight digest you have checked and are licensed to use")
    parser.add_argument("--while-active", action="store_true",
                        help="Let the coding exercise generate while this computer is in use")
    parser.add_argument("--prepare-registry", action="store_true",
                        help="For scheduler, allow a 64 MiB public registry download and offline tests")
    args = parser.parse_args(argv)
    # Older argparse versions can treat an explicit value identical to the
    # default as absent when checking mutually exclusive options.
    if args.scenario is None:
        args.scenario = "controls"
    if args.offline_suite and args.fetch_tools:
        parser.error("--offline-suite requires an existing --cache and excludes downloads")
    if not args.cache and not args.fetch_tools:
        parser.error("Provide --cache for offline tools or allow --fetch-tools")
    if args.while_active and args.scenario != "coding":
        parser.error("--while-active applies to coding only")
    if args.prepare_registry and args.scenario != "scheduler":
        parser.error("--prepare-registry applies to scheduler only")
    supplied = (args.ollama_library, args.ollama_tag, args.approved_sha256)
    if args.scenario == "ollama":
        if not all(supplied) or len(args.approved_sha256) != 64 or any(
                x not in "0123456789abcdef" for x in args.approved_sha256):
            parser.error("Ollama needs an explicit library, tag and approved weight SHA-256")
    elif any(v is not None for v in supplied):
        parser.error("Ollama fixture arguments apply only to --scenario ollama")
    return args


def environment(args, scratch, cache):
    # Do not inherit other test flags, provider credentials, SSH agents or
    # the user's Playwright and Git configuration.
    env = {k: os.environ[k] for k in ("PATH", "LANG", "LC_ALL", "TERM") if k in os.environ}
    env.update(HOME=str(scratch), CFFIXED_USER_HOME=str(scratch), TMPDIR=str(scratch),
               XDG_CACHE_HOME=str(scratch/"cache"), XDG_CONFIG_HOME=str(scratch/"config"),
               XDG_DATA_HOME=str(scratch/"data"),
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
               npm_config_userconfig=os.devnull, npm_config_cache=str(cache/"npm"),
               PLAYWRIGHT_BROWSERS_PATH=str(cache/"browsers"),
               KITHRAILD=str(args.binary), KITHRAIL_TEST_CPU_BROWSER="1")
    if args.offline_suite:
        env.update(UV_THREADPOOL_SIZE="1", RAYON_NUM_THREADS="1", GOMAXPROCS="1")
    if args.scenario in DISPLAY_CASES:
        env["KITHRAIL_TEST_" + args.scenario.upper().replace("-", "_")] = "1"
    elif args.scenario == "safeguards":
        # Inject these states into the private browser fixture only. The
        # daemon remains offline, with neither accounts nor execution grants.
        for flag in ("LIMITS", "HOST_LIMITS", "UPGRADE", "RELOCATION",
                     "VALIDATION", "ACCESS", "SHARE"):
            env[f"KITHRAIL_TEST_{flag}"] = "1"
    elif args.scenario in {"focus", "connect", "providers", "goals", "rewards", "discovery", "supervision", "recap", "farming"}:
        env["KITHRAIL_TEST_" + args.scenario.upper()] = "1"
    elif args.scenario == "ollama":
        env.update(KITHRAIL_TEST_OLLAMA=str(args.ollama_library.absolute()),
                   KITHRAIL_TEST_TAG=args.ollama_tag, KITHRAIL_TEST_SHA=args.approved_sha256)
    elif args.scenario == "guests":
        env["KITHRAIL_TEST_GUEST"] = "1"
    elif args.scenario == "coding":
        env.update(KITHRAIL_TEST_LOCAL_TEAM="1", KITHRAIL_TEST_STREAM="1")
        if args.while_active:
            env["KITHRAIL_TEST_WHILE_ACTIVE"] = "1"
    elif args.scenario == "self":
        env["KITHRAIL_TEST_SELF_SOURCE"] = str(ROOT)
    elif args.scenario == "scheduler":
        env["KITHRAIL_TEST_SCHEDULER_SOURCE"] = str(ROOT)
        if args.prepare_registry:
            env["KITHRAIL_TEST_REGISTRY_MIB"] = "64"
    return env


def exercise(args, ui, scratch, cache):
    env = environment(args, scratch, cache)
    print(f"Testing {args.scenario} on an offline Kithrail node", flush=True)
    run(["node", "tests/dashboard.mjs"], cwd=ui, env=env)


def offline_suite(args, ui, cache, binary_hash, started):
    # The build is shared. Every case gets an independent OS home, browser,
    # daemon and encrypted profile. Do not carry a grant into another case.
    cases = {}
    for name in OFFLINE_CASES:
        case = argparse.Namespace(**dict(vars(args), scenario=name))
        with tempfile.TemporaryDirectory(prefix="kr-ui-") as temp:
            before = time.monotonic_ns()
            exercise(case, ui, Path(temp).resolve(), cache)
            cases[name] = (time.monotonic_ns() - before + 999_999) // 1_000_000
    if sha(args.binary) != binary_hash:
        raise RuntimeError("The daemon changed during dashboard verification")
    return {"suite":"kithrail/dashboard-offline/v1", "status":"passed",
            "daemon_sha256":binary_hash,
            "elapsed_ms":(time.monotonic_ns() - started + 999_999) // 1_000_000,
            "cases_ms":cases}


def main(argv=None):
    args = options(argv)
    started = time.monotonic_ns()
    args.binary = args.binary.resolve(strict=True)
    if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
        raise ValueError("Select the executable kithraild")
    if args.cache:
        args.cache = args.cache.resolve()
        if args.cache.is_relative_to(ROOT):
            raise ValueError("Keep the tool cache outside the source tree")
        if not args.fetch_tools and any(not (args.cache/p).is_dir() for p in ("npm", "browsers")):
            raise ValueError("The offline cache needs both npm/ and browsers/")
    binary_hash = sha(args.binary) if args.offline_suite else None
    with tempfile.TemporaryDirectory(prefix="kr-web-") as temp:
        scratch = Path(temp).resolve()
        cache = args.cache or scratch/"tools"
        ui = scratch/"desktop"
        ui.mkdir()
        for name in ("package.json","package-lock.json","tsconfig.json","index.html","vite.config.ts"):
            shutil.copyfile(ROOT/"desktop"/name, ui/name)
        for name in ("src", "tests"):
            shutil.copytree(ROOT/"desktop"/name, ui/name, symlinks=True,
                            ignore=shutil.ignore_patterns(".DS_Store", "*.log"))
        env = environment(args, scratch, cache)
        frontend(scratch, env, cache, scratch/"notices", not args.fetch_tools)
        if args.fetch_tools:
            run(["node","node_modules/playwright/cli.js","install","--only-shell","chromium"],
                cwd=ui, env=env)
        if args.offline_suite:
            report = offline_suite(args, ui, cache, binary_hash, started)
        else:
            exercise(args, ui, scratch, cache)
    if args.offline_suite:
        # Fixed keys and numeric timings only. A failure must never leave a
        # success record, even if the failure happens during profile cleanup.
        print(json.dumps(report, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main()
