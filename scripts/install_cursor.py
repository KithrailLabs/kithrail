#!/usr/bin/env python3
"""Build the optional Cursor adapter from the pinned official package for one device."""
import argparse
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile

SOURCE = Path(__file__).resolve().parents[1] / "workers" / "cursor"
# Keep this advisory inventory in step with providers/src/cursor.rs. The
# daemon independently selects and tests its runtime inside the sandbox.
SYSTEM_NODES = (Path("/usr/bin/node"), Path("/usr/local/bin/node"))
if sys.platform == "darwin":
    SYSTEM_NODES += (Path("/Applications/ChatGPT.app/Contents/Resources/node"),
                     Path("/opt/homebrew/bin/node"))


def runtime_notice(home, build_node):
    """Compare the shell's build tool to daemon locations without running them."""
    adapters = home / "adapters"
    root = adapters / "cursor-node"
    standalone = root / "bin/node"
    candidates = list(SYSTEM_NODES)
    try:
        for folder in (adapters, adapters / "cursor", root, standalone.parent):
            info = folder.lstat()
            if (not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid()
                    or stat.S_IMODE(info.st_mode) != 0o700):
                break
        else:
            info = standalone.lstat()
            if (stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
                    and info.st_nlink == 1 and stat.S_IMODE(info.st_mode) in (0o500, 0o700)):
                candidates.insert(0, standalone)
    except OSError:
        pass
    found = False
    for node in candidates:
        try:
            info = node.stat()
            if stat.S_ISREG(info.st_mode) and info.st_mode & 0o111:
                found = True
                if node.samefile(build_node):
                    return "The build Node is in a supported location. Kithrail checks the sandbox separately."
        except OSError:
            continue
    if found:
        return ("The installer tested a different Node than the daemon can use. "
                "Check the runtime in Setup guide before signing in.")
    return ("Cursor cannot start yet. The daemon cannot use Node only on the shell PATH. "
            "Install a trusted standalone Node.js 22.13 or newer at adapters/cursor-node/bin/node "
            "in this profile and check provider_files.node with kithraild doctor.")


def private(directory):
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    info = directory.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise SystemExit(f"Expected a private directory owned by this account (mode 0700), {directory}")


def default_profile():
    if "KITHRAIL_HOME" in os.environ:
        return Path(os.environ["KITHRAIL_HOME"])
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/Kithrail"
    return Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local/share")) / "kithrail"


def deploy(home, work, upgrade):
    """Stage before replacing anything. Keep an explicit upgrade reversible."""
    import fcntl

    target = home / "adapters/cursor"
    private(home)
    private(target.parent)
    with tempfile.TemporaryDirectory(prefix=".install-", dir=target.parent) as pending:
        staged = Path(pending) / "cursor"
        staged.mkdir(mode=0o700)
        for folder in ("node_modules", "dist"):
            shutil.copytree(work / folder, staged / folder, symlinks=True)
        for file in ("package.json", "package-lock.json"):
            shutil.copyfile(work / file, staged / file)
        if not upgrade:
            if os.path.lexists(target):
                raise SystemExit("The destination is occupied. Review it before upgrading.")
            staged.rename(target)
            return None

        # The same advisory lock that kithraild holds for its lifetime.
        fd = os.open(home / "daemon.lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
        with os.fdopen(fd, "rb+") as lock:
            meta = os.fstat(lock.fileno())
            if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or meta.st_uid != os.getuid():
                raise SystemExit("Check the daemon lock and its ownership.")
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise SystemExit("Stop this node before upgrading its Cursor adapter.") from None
            if target.is_symlink() or not target.is_dir():
                raise SystemExit("Upgrade requires an existing local Kithrail adapter.")
            private(target)
            package = target / "package.json"
            if package.is_symlink() or not package.is_file() or package.stat().st_size > 65536:
                raise SystemExit("Existing Kithrail adapter manifest unavailable.")
            manifest = json.loads(package.read_text())
            if manifest.get("name") != "kithrail-cursor-adapter" or manifest.get("private") is not True:
                raise SystemExit("The current destination is not a Kithrail adapter.")
            backup = Path(tempfile.mkdtemp(prefix="cursor-previous-", dir=target.parent)) / "cursor"
            try:
                target.rename(backup)
                staged.rename(target)
            except BaseException:
                if backup.exists() and not os.path.lexists(target):
                    backup.rename(target)
                if not backup.exists():
                    backup.parent.rmdir()
                raise
            return backup


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--home", type=Path, default=default_profile())
    parser.add_argument("--offline", action="store_true", help="Use the npm cache only")
    parser.add_argument("--cache", type=Path, help="Use an existing npm cache")
    parser.add_argument("--upgrade", action="store_true",
                        help="Replace a stopped node’s Kithrail adapter and keep a private backup")
    args = parser.parse_args()
    if sys.platform not in ("darwin", "linux") or not args.home.is_absolute() or os.getuid() == 0:
        parser.error("Run as the owner of an absolute Kithrail profile on macOS or Linux")
    target = args.home / "adapters/cursor"
    if os.path.lexists(target) and not args.upgrade:
        parser.error(f"Destination is already occupied, {target}")
    if args.upgrade and (target.is_symlink() or not target.is_dir()):
        parser.error("No local Kithrail adapter to upgrade")
    node = shutil.which("node")
    npm = shutil.which("npm")
    if not node or not npm:
        parser.error("Install Node.js 22.13 or later and npm first")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="kithrail-cursor-") as temp:
        root = Path(temp).resolve()
        work = root / "src"
        (root / "user").mkdir()
        (work / "src").mkdir(parents=True)
        (work / "tests").mkdir()
        for item in ["package.json", "package-lock.json", "tsconfig.json", "src/main.ts", "src/turn.ts", "tests/turn.mjs"]:
            shutil.copyfile(SOURCE / item, work / item)
        env = {"PATH": os.environ["PATH"], "HOME": str(root / "user"), "TMPDIR": str(root),
               "npm_config_cache": str((args.cache or root / "cache").resolve()),
               "npm_config_userconfig": os.devnull, "npm_config_audit": "false",
               "npm_config_fund": "false", "npm_config_ignore_scripts": "true",
               "npm_config_engine_strict": "true"}
        if args.offline:
            env["npm_config_offline"] = "true"

        def run(*command):
            subprocess.run(command, cwd=work, env=env, check=True, stdin=subprocess.DEVNULL)

        run(npm, "ci")
        run(node, "node_modules/typescript/bin/tsc")
        run(node, "--test", "tests/turn.mjs")
        run(npm, "prune", "--omit=dev")
        run(node, "dist/main.js", "--probe")
        run(node, "dist/main.js", "--probe-login")
        version = json.loads((work / "node_modules/@cursor/sdk/package.json").read_text())["version"]
        expected = json.loads((work / "package.json").read_text())["dependencies"]["@cursor/sdk"]
        if version != expected:
            raise SystemExit("Installed Cursor SDK differs from the requested version")
        # Include only runtime files. Do not ship npm configuration or build tools.
        backup = deploy(args.home, work, args.upgrade)
        if backup is not None:
            print(f"Kept the previous adapter in {backup}")
        print(f"Installed Kithrail Cursor adapter for @cursor/sdk {version} in {target}")
        print(runtime_notice(args.home, node))
        print("No account, model assignment or spending allowance was changed.")


if __name__ == "__main__":
    main()
