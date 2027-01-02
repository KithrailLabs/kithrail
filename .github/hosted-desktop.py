"""Check two real Tauri connections to one disposable, offline Linux daemon.

Run after the native debug build on a trusted hosted push. No KVM, model,
provider account, external profile or desktop session is needed. Only the
bounded summary reaches the job log. The test does not qualify an installer.
"""
from contextlib import contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import resource
import signal
import stat
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
PUSH = dict(GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted", RUNNER_OS="Linux",
            GITHUB_REPOSITORY="KithrailLabs/kithrail", GITHUB_EVENT_NAME="push")
MACHINES = {"X64": ("x86_64", 62), "ARM64": ("aarch64", 183)}
CONNECTED = b"Kithrail dashboard connected"


class Failure(Exception):
    """Only fixed stage labels, never a child message or profile contents."""


def require(condition, stage):
    if not condition:
        raise Failure(stage)


def metadata(env):
    arch = env.get("RUNNER_ARCH")
    require(all(env.get(k) == v for k, v in PUSH.items()) and arch in MACHINES, "runner")
    target = MACHINES[arch][0] + "-unknown-linux-gnu"
    ref, commit = env.get("GITHUB_REF", ""), env.get("GITHUB_SHA", "")
    run, attempt = env.get("GITHUB_RUN_ID", ""), env.get("GITHUB_RUN_ATTEMPT", "")
    require(ref in ("refs/heads/main", "refs/heads/ci/native-builds")
            and re.fullmatch("[0-9a-f]{40}", commit)
            and all(re.fullmatch("[1-9][0-9]{0,19}", v) for v in (run, attempt))
            and env.get("GITHUB_WORKSPACE") == str(ROOT)
            and env.get("RUSTUP_TOOLCHAIN") == "stable-" + target, "build identity")
    return dict(repository=env["GITHUB_REPOSITORY"], ref=ref, commit=commit, run_id=run,
                run_attempt=attempt, target=target)


def checkout(commit):
    env = dict(PATH="/usr/bin:/bin", GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0")
    def git(*args):
        return subprocess.run(["/usr/bin/git", *args], cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=15, check=True).stdout
    require(git("rev-parse", "--show-toplevel", "HEAD").splitlines() ==
            [os.fsencode(ROOT), commit.encode("ascii")], "checkout")
    git("diff", "--quiet", "--no-ext-diff", "--no-textconv", "HEAD", "--")


def fingerprint(binary, machine):
    require(binary.resolve(strict=True) == binary and binary.is_file() and os.access(binary, os.X_OK),
            "native executable")
    with binary.open("rb") as source:
        header = source.read(20)
        require(header[:7] == b"\x7fELF\x02\x01\x01"
                and header[18:20] == machine.to_bytes(2, "little"), "ELF architecture")
        h = sha256(header)
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def environment(folder):
    # Fresh XDG state and a short Unix socket path. In particular, inherit
    # neither runner credentials nor a display, session bus or WebKit flags.
    private = folder / "run"
    private.mkdir(mode=0o700)
    return dict(PATH="/usr/bin:/bin", HOME=str(folder), TMPDIR=str(folder), LANG="C.UTF-8",
                KITHRAIL_HOME=str(folder / "node"), KITHRAIL_KEY_FILE=str(folder / "key"),
                XDG_RUNTIME_DIR=str(private), XDG_DATA_HOME=str(folder / "data"),
                XDG_CACHE_HOME=str(folder / "cache"), XDG_CONFIG_HOME=str(folder / "config"),
                GSETTINGS_BACKEND="memory", GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1")


@contextmanager
def child(args, env, output=subprocess.DEVNULL):
    process = subprocess.Popen(args, cwd=env["HOME"], env=env, stdin=subprocess.DEVNULL,
                               stdout=output, stderr=subprocess.DEVNULL, start_new_session=True)
    try:
        yield process
    finally:
        # Only terminate our own private process group on an interrupted run.
        if process.poll() is None:
            for sig in (signal.SIGTERM, signal.SIGKILL):
                try:
                    os.killpg(process.pid, sig)
                except ProcessLookupError:
                    pass
                try:
                    process.wait(timeout=3)
                    break
                except subprocess.TimeoutExpired:
                    if sig == signal.SIGKILL:
                        raise


def run(args, env, stage, timeout=15):
    # A WebKit helper may briefly outlive the window. Don't wait on an
    # inherited stdout pipe, or pass any browser diagnostics to the job log.
    with tempfile.TemporaryFile(dir=env["TMPDIR"]) as out:
        try:
            with child(args, env, out) as process:
                require(process.wait(timeout=timeout) == 0, stage)
        except (OSError, subprocess.SubprocessError):
            raise Failure(stage) from None
        out.seek(0)
        data = out.read(1024 * 1024 + 1)
        require(len(data) <= 1024 * 1024, stage)
        return data


def idle_device(raw):
    def unique_fields(fields):
        value = dict(fields)
        require(len(value) == len(fields), "ambiguous status")
        return value

    state = json.loads(raw, object_pairs_hook=unique_fields)
    require(type(state) is dict and state.get("network") is False and state.get("peers") == {}
            and state.get("accounts") == {} and state.get("bindings") == []
            and state.get("projects") == [] and state.get("jobs") == []
            and state.get("rewards") == {"state": "unanswered"}
            and type(state.get("contribution")) is dict
            and state["contribution"].get("enabled") is False, "offline idle state")
    device = state.get("device")
    require(type(device) is dict and all(type(device.get(k)) is str and re.fullmatch("[0-9a-f]{64}", device[k])
                                         for k in ("id", "endpoint", "encryption")), "device identity")
    return device


def reconnect(folder, daemon, desktop):
    env = environment(folder)
    control = folder / "node/control.sock"
    # Each launch receives its own cookie-protected X server and session bus.
    # Run as the ordinary runner user, with the default WebKit sandbox.
    launch = ["/usr/bin/xvfb-run", "-a", "-s", "-screen 0 1440x960x24 -nolisten tcp",
              "/usr/bin/dbus-run-session", "--", desktop, "--verify-desktop"]
    with child([daemon, "serve", "--offline"], env) as server:
        def snapshot():
            info = control.lstat()
            require(server.poll() is None and stat.S_ISSOCK(info.st_mode)
                    and not info.st_mode & 0o077 and info.st_uid == os.getuid(), "daemon socket")
            return info.st_dev, info.st_ino, idle_device(run([daemon, "status"], env, "status"))

        try:
            limit = time.monotonic() + 30
            while not control.is_socket():
                require(server.poll() is None and time.monotonic() < limit, "daemon startup")
                time.sleep(0.05)
            initial = snapshot()
            for stage in ("first connection", "reconnection"):
                log = run(launch, env, stage, timeout=45)
                require(log.splitlines().count(CONNECTED) == 1, stage)
                require(snapshot() == initial, "daemon continuity")
        finally:
            shutdown = server.poll() is None and control.is_socket()
            if shutdown:
                run([daemon, "shutdown"], env, "shutdown")
                require(server.wait(timeout=15) == 0 and not os.path.lexists(control), "socket cleanup")
        require(shutdown, "daemon continuity")


def check(identity, arch):
    cpu, machine = MACHINES[arch]
    require(sys.platform == "linux" and os.uname().machine == cpu and os.geteuid() != 0, "native host")
    checkout(identity["commit"])
    binaries = ROOT / "target" / identity["target"] / "debug"
    daemon, desktop = binaries / "kithraild", binaries / "kithrail-desktop"
    digests = {p.name: fingerprint(p, machine) for p in (daemon, desktop)}
    with tempfile.TemporaryDirectory(prefix="krd.", dir="/tmp") as temp:
        folder = Path(temp)
        require(not folder.resolve().is_relative_to(ROOT), "private profile")
        reconnect(folder, daemon, desktop)
    require(digests == {p.name: fingerprint(p, machine) for p in (daemon, desktop)}, "binary stability")
    return dict(identity, schema="kithrail.hosted-desktop.v1", status="passed", binary_sha256=digests,
                dashboard_connections=2, offline_idle_snapshots=3, same_daemon=True,
                same_device=True, socket_removed=True, package_verified=False, guest_verified=False)


def main():
    try:
        require(len(sys.argv) == 1, "arguments")
        identity = metadata(os.environ)
    except Failure:
        print("Only for trusted hosted Linux builds on a reviewed push.", file=sys.stderr)
        return 2
    try:
        os.umask(0o077)
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
        report = check(identity, os.environ["RUNNER_ARCH"])
        line = json.dumps(report, sort_keys=True, separators=(",", ":"))
        require(len(line) <= 1024, "summary")
    except Failure as exc:
        print(f"Hosted Linux desktop check failed at {exc}.", file=sys.stderr)
        return 1
    except (OSError, ValueError, RecursionError, subprocess.SubprocessError):
        print("Hosted Linux desktop command failed, timed out or returned invalid data.", file=sys.stderr)
        return 1
    print(line)
    return 0


if __name__ == "__main__":
    def interrupted(*_):
        raise InterruptedError
    signal.signal(signal.SIGTERM, interrupted)
    raise SystemExit(main())
