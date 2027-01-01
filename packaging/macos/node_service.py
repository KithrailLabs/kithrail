#!/usr/bin/env python3
"""Print or verify a personal launchd job. Never install it or start a process."""
import argparse
import os
from pathlib import Path
import plistlib
import stat
import sys

LABEL = "com.kithraillabs.kithrail.node"


def regular(path, *, owner, private=False):
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
            or info.st_uid not in owner or info.st_mode & (0o7077 if private else 0o7022)):
        raise ValueError(f"Expected a regular, protected file at {path}")
    return info


def directory(path, *, owner, private=False):
    info = path.lstat()
    if (not path.is_absolute() or path.resolve(strict=True) != path
            or not stat.S_ISDIR(info.st_mode) or info.st_uid not in owner
            or info.st_mode & (0o077 if private else 0o022)):
        raise ValueError(f"Check the directory owner, permissions and resolved path at {path}")


def render(bundle, home, transport):
    """Inspect only metadata for the existing profile. No database or keyring reads."""
    if transport not in ("offline", "saved"):
        raise ValueError("Choose offline or saved peer transport")
    user = os.geteuid()
    profile = home / "Library/Application Support/Kithrail"
    directory(home, owner={user})
    directory(profile, owner={user}, private=True)
    if regular(profile / "organization.sqlite", owner={user}).st_size < 4096:
        raise ValueError("Set up the existing personal profile before preparing a service")

    # The independently checked package must be in its final location.
    contents = bundle / "Contents"
    daemon = contents / "MacOS/kithraild"
    for folder in (bundle, contents, daemon.parent):
        directory(folder, owner={user, 0})
    info = contents / "Info.plist"
    if regular(info, owner={user, 0}).st_size > 65536:
        raise ValueError("Unexpected application metadata size")
    metadata = plistlib.loads(info.read_bytes())
    if not isinstance(metadata, dict) or metadata.get("CFBundleIdentifier") != "com.kithraillabs.kithrail":
        raise ValueError("Select the verified Kithrail application")
    if not regular(daemon, owner={user, 0}).st_size or not os.access(daemon, os.X_OK):
        raise ValueError("Expected the executable bundled kithraild")

    peer_mode = "--offline" if transport == "offline" else "--resume-network"
    return plistlib.dumps({
        "Label": LABEL,
        "LimitLoadToSessionType": "Aqua",
        "ProgramArguments": [str(daemon), "--home", str(profile), "serve",
                             "--existing-profile", peer_mode],
        "EnvironmentVariables": {"HOME": str(home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"},
        "RunAtLoad": True,
        "KeepAlive": {"SuccessfulExit": False},
        "ThrottleInterval": 60,
        "ExitTimeOut": 30,
        "Umask": 0o077,
        "HardResourceLimits": {"Core": 0},
    })


def verify(path, expected):
    if (regular(path, owner={os.geteuid()}, private=True).st_size != len(expected)
            or path.read_bytes() != expected):
        raise ValueError("Job differs from the selected package, profile or restart policy")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path, help="Verified installed .app path")
    parser.add_argument("--transport", choices=["offline", "saved"], default="offline",
                        help="Disable peers, or explicitly resume the saved desktop peer choice")
    parser.add_argument("--check", type=Path, help="Compare a private plist with this exact setup")
    args = parser.parse_args()
    if sys.platform != "darwin" or os.geteuid() == 0:
        parser.error("Use a macOS personal login without sudo")
    if not os.environ.get("HOME") or any(k in os.environ for k in ("KITHRAIL_HOME", "KITHRAIL_KEY_FILE")):
        parser.error("Use the default personal profile with macOS Keychain")
    try:
        expected = render(args.bundle, Path(os.environ["HOME"]), args.transport)
        if args.check:
            verify(args.check, expected)
            print(f"Verified {LABEL} for {args.transport} transport. No service changes made.")
        else:
            sys.stdout.buffer.write(expected)
    except (ValueError, OSError, plistlib.InvalidFileException) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
