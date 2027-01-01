#!/usr/bin/env python3
"""Opt in to fetching pinned Rust notice inputs for later offline packaging.

Only run against a trusted checkout. This never invokes Cargo, unpacks an
archive, edits the registry, or reuses a pre-existing output directory.
"""
import argparse
from hashlib import sha256
from http.client import HTTPSConnection
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
if __name__ == "__main__":
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(HERE))
import rust_notices as rust

CRATE_LIMIT = 64 * rust.MIB
NOTICE_LIMIT = 65_536
RAW = re.compile(
    r"https://raw\.githubusercontent\.com"
    r"(/[a-zA-Z0-9][a-zA-Z0-9-]*/[a-zA-Z0-9_-][a-zA-Z0-9_.-]*/[a-fA-F0-9]{40}/"
    r"(?i:LICEN[SC]E|COPYRIGHT)(?:[_.+-][a-zA-Z0-9_.+-]+)?)")


def sources(root, home):
    from notice_sources import urls

    locked = rust.packages(root)
    # Cargo names and pre-release versions can both contain hyphens. Never
    # guess their boundary from the combined archive filename.
    names = {}
    for filename in rust.LOCKS.values():
        lock = tomllib.loads(rust.checked_file(root/filename, 8 * rust.MIB).decode())
        for row in lock["package"]:
            name = row["name"]
            key = f"{name}-{row['version']}"
            if key in locked and (not re.fullmatch(r"[a-zA-Z0-9_-]{1,100}", name)
                                  or names.setdefault(key, name) != name):
                raise ValueError("Ambiguous crate name")
    directories = list(rust.caches(home, None))
    pending = {}
    for key, pin in sorted(locked.items()):
        filename = key + ".crate"
        present = False
        for folder in directories:
            if os.path.lexists(folder/filename):
                if sha256(rust.checked_file(folder/filename, CRATE_LIMIT)).hexdigest() != pin:
                    raise ValueError(f"Wrong checksum in Cargo cache for {filename}")
                present = True
        if not present:
            pending[filename] = ("static.crates.io", f"/crates/{names[key]}/{filename}", pin, CRATE_LIMIT)
    for pin, url in sorted(urls(root).items()):
        match = RAW.fullmatch(url)
        if not match or not re.fullmatch("[a-f0-9]{64}", pin):
            raise ValueError("Expected a pinned upstream notice")
        pending[pin+".txt"] = ("raw.githubusercontent.com", match[1], pin, NOTICE_LIMIT)
    return pending


def download(host, path, pin, limit):
    # Direct TLS has no proxy, cookie jar, account lookup or redirect handler.
    connection = HTTPSConnection(host, timeout=60)
    try:
        connection.request("GET", path)
        with connection.getresponse() as response:
            if response.status != 200:
                raise ValueError(f"HTTP {response.status} for {host}{path}")
            size = response.getheader("Content-Length")
            if size is not None and not 0 < int(size) <= limit:
                raise ValueError(f"Unexpected size for {host}{path}")
            data = response.read(limit + 1)
            if not data or len(data) > limit or sha256(data).hexdigest() != pin:
                raise ValueError(f"Unexpected bytes for {host}{path}")
            return rust.text_bytes(data) if host == "raw.githubusercontent.com" else data
    finally:
        connection.close()


def prepare(output):
    root = HERE.parent
    home = rust.cargo_home()
    parent = output.parent.resolve(strict=True)
    dest = parent/output.name
    if (not output.name or output.name == ".." or os.path.lexists(dest)
            or parent.is_relative_to(root) or parent.is_relative_to(home.resolve())):
        raise ValueError("Choose a new directory outside the checkout and Cargo home")
    pending = sources(root, home)
    with tempfile.TemporaryDirectory(dir=parent, prefix="kr-notices-") as scratch:
        folder = Path(scratch)
        for filename, request in pending.items():
            data = download(*request)
            with (folder/filename).open("xb") as stream:
                stream.write(data)
        # Reserve the name exclusively even if it appeared during a download.
        dest.mkdir(mode=0o700)
        linked = []
        try:
            for filename in pending:
                os.link(folder/filename, dest/filename)
                linked.append(dest/filename)
        except OSError:
            for path in linked:
                path.unlink(missing_ok=True)
            if not any(dest.iterdir()):
                dest.rmdir()
            raise
    archives = sum(name.endswith(".crate") for name in pending)
    return {"archives": archives, "notices": len(pending) - archives}


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    print(json.dumps(prepare(args.output), sort_keys=True))


if __name__ == "__main__":
    main()
