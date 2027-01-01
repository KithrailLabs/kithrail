#!/usr/bin/env python3
"""Run offline Core tests in a managed Linux guest or private x86 peer VM.

Requires a cached Cargo workspace, the matching Rust musl target and Zig.
No hosted account, KITH sidecar, developer checkout or host share enters a guest.
"""
import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
SUITES = ("core", "identity", "scheduler", "store", "runtime")
EXTRA_SUITES = ("sync", "providers", "claude-code", "inference", "publisher", "project")
ARCHES = ("aarch64", "x86_64")


def build_env(work, target, jobs):
    # The build reads the user's toolchain cache. A profile, live provider
    # variables and guest inputs from another test must never be inherited.
    result = {k: os.environ[k] for k in (
        "PATH", "DEVELOPER_DIR", "SDKROOT", "RUSTUP_TOOLCHAIN", "LANG",
    ) if k in os.environ}
    for name, directory in (("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")):
        result[name] = str(Path(os.environ.get(name, Path.home()/directory)).resolve())
    home = work/"home"
    home.mkdir(mode=0o700)
    result.update(HOME=str(home), CARGO_TARGET_DIR=str(target), CARGO_BUILD_JOBS=str(jobs),
                  CARGO_INCREMENTAL="0", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
                  GIT_TERMINAL_PROMPT="0", TMPDIR=str(work), PYTHONDONTWRITEBYTECODE="1")
    return result


def cross(env, work, arch, sysroot=None):
    if arch not in ARCHES:
        raise ValueError("Unsupported Linux architecture")
    zig = shutil.which("zig", path=env["PATH"])
    if not zig:
        raise ValueError("Install Zig before running the offline cross-build")
    tools = work/"cross"
    tools.mkdir(mode=0o700)
    target = arch+"-unknown-linux-musl"
    suffix = target.replace("-", "_")
    result = env.copy()
    result.update(PATH=str(tools)+os.pathsep+env["PATH"],
                  ZIG_LOCAL_CACHE_DIR=str(work/"zig-local"),
                  ZIG_GLOBAL_CACHE_DIR=str(Path(env["CARGO_TARGET_DIR"])/"zig-cache"))
    flags = "-C strip=symbols"
    if sysroot:
        if any(c.isspace() for c in str(sysroot)) or not (sysroot/"lib"/"rustlib"/target/"lib").is_dir():
            raise ValueError("Use a Rust sysroot without whitespace containing the target standard library")
        flags = f"--sysroot={sysroot} {flags}"
    result["CARGO_TARGET_"+suffix.upper()+"_RUSTFLAGS"] = flags
    result["CARGO_TARGET_"+suffix.upper()+"_LINKER"] = "rust-lld"
    # OpenSSL invokes plain 'ranlib' during the build. Apple's host ranlib
    # rewrites valid GNU archives as Mach-O archives, corrupting the link.
    # Keep the target wrapper out of the host build's environment.
    for name, verb in (("CC", "cc"), ("CXX", "c++"), ("AR", "ar"), ("RANLIB", "ranlib")):
        path = tools/("ranlib" if name == "RANLIB" else "cross-"+verb)
        program = "exec "+shlex.quote(str(Path(zig).resolve()))+" "+verb
        if name in ("CC", "CXX"):
            body = ('#!/bin/bash\nargs=()\nfor arg in "$@"; do\n'
                    '  case "$arg" in --target=*) continue ;; esac\n'
                    '  args+=("$arg")\ndone\n'
                    +program+" -target "+arch+'-linux-musl -fno-sanitize=all "${args[@]}"\n')
        else:
            body = '#!/bin/sh\n'+program+' "$@"\n'
        path.write_text(body)
        path.chmod(0o700)
        result[name+"_"+suffix] = str(path)
        if name == "RANLIB":
            result[name] = str(path)
    return result, target


def cargo(env, action, *args):
    command = ["cargo", action, "--locked", "--offline", "--message-format=json", *args]
    result = subprocess.run(command, cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True)
    artifacts = {}
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if item.get("reason") == "compiler-message":
            print(item["message"].get("rendered", ""), file=sys.stderr, end="")
        elif item.get("reason") == "compiler-artifact" and item.get("executable"):
            name = item["target"]["name"]
            if name in artifacts:
                raise ValueError(f"Ambiguous Cargo executable {name}")
            artifacts[name] = Path(item["executable"]).resolve(strict=True)
    result.check_returncode()
    return artifacts


def guest_tests(args, env, work):
    image = json.loads((args.image/"image.json").read_text())
    linux, target = cross(env, work, image["arch"], args.sysroot)
    suites = list(dict.fromkeys(args.suite or SUITES))
    packages = [value for s in suites for value in ("-p", "kithrail-"+s)]
    binaries = cargo(linux, "test", "--target", target, "--no-run", "--lib", *packages)
    launcher = cargo(env, "test", "-p", "kithrail-isolation", "--test", "guest_program",
                     "--no-run")["guest_program"]
    for suite in suites:
        binary = binaries["kithrail_"+suite.replace("-", "_")]
        launch = dict(env, KITHRAIL_TEST_BINARY=str(binary), KITHRAIL_IMAGE=str(args.image),
                      KITHRAIL_VM=str(args.helper))
        if suite == "runtime":
            # This suite replays the encrypted cache's 2 GiB safety floor.
            launch["KITHRAIL_TEST_DISK_MIB"] = "3072"
        if args.exact:
            launch["KITHRAIL_TEST_NAME"] = args.exact
        print("Testing", suite, "in", target, flush=True)
        subprocess.run([launcher, "standalone_linux_tests", "--ignored", "--exact", "--nocapture"],
                       cwd=work, env=launch, check=True)


def peer_tests(args, env, work):
    linux, target = cross(env, work, "x86_64", args.sysroot)
    binaries = cargo(linux, "build", "--target", target, "--bins", "-p", "kithraild",
                     "-p", "kithrail-isolation", "-p", "kithrail-guest")
    bridge = cargo(linux, "build", "--target", target, "-p", "kithrail-guest",
                   "--example", "peer_bridge")["peer_bridge"]
    image = work/"image"

    def run(script, *params):
        subprocess.run([sys.executable, "-B", HERE/script, *params], cwd=ROOT, env=env, check=True)

    run("build_guest.py", "--arch", "x86_64", "--offline", "--cache", args.cache,
        "--binary", binaries["kithrail-guest"], "--output", image)
    options = ["--linux", binaries["kithraild"], "--bridge", bridge, "--cache", args.cache,
               "--image", image]
    if args.exercise != "accounts":
        # The synthetic account exercise lives entirely inside QEMU. Build a
        # second native daemon only for cross-OS synchronization.
        host = cargo(env, "build", "-p", "kithraild")["kithraild"]
        run("verify_peer_os.py", *options, "--native", host,
            "--rounds", str(args.rounds), "--skew", str(args.skew))
    if args.exercise != "sync":
        run("verify_account_pool.py", *options, "--helper", binaries["kithrail-vm"])


def existing(value):
    return Path(value).resolve(strict=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--sysroot", type=existing, help="Optional separate Rust target sysroot")
    commands = parser.add_subparsers(dest="mode", required=True)
    guest = commands.add_parser("guest", help="Use a provisioned native private Core guest")
    guest.add_argument("--helper", type=existing, required=True)
    guest.add_argument("--image", type=existing, required=True)
    guest.add_argument("--suite", choices=SUITES+EXTRA_SUITES, action="append",
                       help="Repeat for more suites. The default covers "+", ".join(SUITES))
    guest.add_argument("--exact", help="Run one named test from a single explicit suite")
    peers = commands.add_parser("peers", help="Use the x86-64 QEMU simulator with no network card")
    peers.add_argument("--cache", required=True, type=existing, help="Pinned offline Alpine files")
    peers.add_argument("--rounds", type=int, default=3)
    peers.add_argument("--skew", type=int, default=-90)
    peers.add_argument("--exercise", choices=("sync", "accounts", "both"), default="both")
    args = parser.parse_args()
    if os.name != "posix" or args.jobs < 1:
        parser.error("Use a Unix host with at least one compiler job")
    if args.mode == "guest" and args.exact and len(args.suite or []) != 1:
        parser.error("--exact requires one explicit --suite")
    parent = Path(tempfile.gettempdir()).resolve()
    if parent == ROOT or ROOT in parent.parents:
        parser.error("Set TMPDIR to a private build location outside the checkout")
    with tempfile.TemporaryDirectory(prefix="kr-linux-") as tmp:
        work = Path(tmp).resolve()
        env = build_env(work, work/"target", args.jobs)
        if args.mode == "guest":
            guest_tests(args, env, work)
        else:
            peer_tests(args, env, work)


if __name__ == "__main__":
    main()
