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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--home", type=Path, default=default_profile())
    parser.add_argument("--offline", action="store_true", help="Use the npm cache only")
    parser.add_argument("--cache", type=Path, help="Use an existing npm cache")
    args = parser.parse_args()
    if sys.platform not in ("darwin", "linux") or not args.home.is_absolute() or os.getuid() == 0:
        parser.error("Run as the owner of an absolute Kithrail profile on macOS or Linux")
    target = args.home / "adapters/cursor"
    if os.path.lexists(target):
        parser.error(f"Destination is already occupied, {target}")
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
        version = json.loads((work / "node_modules/@cursor/sdk/package.json").read_text())["version"]
        expected = json.loads((work / "package.json").read_text())["dependencies"]["@cursor/sdk"]
        if version != expected:
            raise SystemExit("Installed Cursor SDK differs from the requested version")
        # Include only runtime files. Do not ship npm configuration or build tools.
        private(args.home)
        private(target.parent)
        target.mkdir()
        try:
            for folder in ("node_modules", "dist"):
                shutil.copytree(work / folder, target / folder, symlinks=True)
            for file in ("package.json", "package-lock.json"):
                shutil.copyfile(work / file, target / file)
        except BaseException:
            shutil.rmtree(target)
            raise
        print(f"Installed Kithrail Cursor adapter for @cursor/sdk {version} in {target}")
        print("No account, model assignment or spending allowance was changed.")


if __name__ == "__main__":
    main()
