"""Rebuild the Rust notice file offline from the two locked package sets.

This is a source inventory. A matching archive or a notice file alone
does not establish redistribution rights or identify all linked code.
"""
import argparse
import gzip
from hashlib import sha256
import io
import json
import os
from pathlib import Path
import re
import sys
import tarfile
import tomllib

HERE = Path(__file__).resolve().parent
if __name__ == "__main__":
    sys.path.insert(0, str(HERE))
import model_build
import notice_sources

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
LOCKS = {"runtime": "Cargo.lock", "models": "workers/inference/Cargo.lock"}
POSTCARD = "postcard-1.2.0"
# This mirror is also checked against the upstream tree by test_postcard.
PATCHES = {
    POSTCARD: "5431b3dcfdf6d1985c87d11f267a171c0dec0a8cd544c6727b747d36365f1fca",
    model_build.CANDLE_PACKAGE: model_build.CANDLE_CHECKSUM,
}
NOTICE = re.compile(
    r"(?:LICEN[SC]ES?|COPYRIGHTS?|COPYING|NOTICES?|UNLICENSE)(?:[-_.+][a-z0-9._+-]+)?"
    r"|LICEN[SC]ES?/[a-z0-9._+-]+\.txt", re.ASCII | re.IGNORECASE)
MIB = 1024 * 1024


def checked_file(path, limit):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > limit:
        raise ValueError(f"Expected a bounded regular file for {path.name}")
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    if not raw or len(raw) > limit:
        raise ValueError(f"Invalid file size for {path.name}")
    return raw


def packages(source):
    locked = {}
    for filename in LOCKS.values():
        lock = tomllib.loads(checked_file(source / filename, 8 * MIB).decode())
        for row in lock["package"]:
            name, version = row["name"], row["version"]
            if not (re.fullmatch(r"[a-zA-Z0-9_-]{1,100}", name)
                    and re.fullmatch(r"[0-9][a-zA-Z0-9_.+-]{0,99}", version)):
                raise ValueError("Unexpected package name or version")
            key = f"{name}-{version}"
            if "source" not in row:
                if name == "kithraild" or name.startswith("kithrail-"):
                    continue
                if key not in PATCHES:
                    raise ValueError(f"Review the unrecognized path dependency {key}")
                pin = PATCHES[key]
            elif row["source"] == REGISTRY:
                pin = row.get("checksum", "")
            else:
                raise ValueError(f"Unrecognized Rust source for {key}")
            if (not isinstance(pin, str) or not re.fullmatch("[0-9a-f]{64}", pin)
                    or locked.setdefault(key, pin) != pin or PATCHES.get(key, pin) != pin):
                raise ValueError(f"Missing or conflicting checksums for {key}")
    return locked


def caches(home, extra):
    # Cargo may have more than one index. Never walk writable registry/src
    # directories, infer a version from an adjacent directory or extract a crate.
    registry = home / "registry"
    cache = registry / "cache"
    if registry.is_symlink() or cache.is_symlink():
        raise ValueError("Linked Cargo registry cache")
    if cache.exists():
        for directory in sorted(cache.iterdir()):
            if re.fullmatch(r"[a-z0-9.-]+-[a-f0-9]{16}", directory.name):
                if directory.is_symlink() or not directory.is_dir():
                    raise ValueError("Expected an ordinary Cargo cache directory")
                yield directory
    if extra is not None:
        if extra.is_symlink() or not extra.is_dir():
            raise ValueError("Expected a directory of additional locked archives")
        yield extra


def selected(name):
    return NOTICE.fullmatch(name) and not name.lower().endswith((".rs", ".py", ".toml"))


def text_bytes(data):
    if not data or len(data) > MIB or b"\x00" in data:
        raise ValueError("Invalid third-party notice text")
    data.decode("utf-8")
    return data


class LimitedReader:
    """Bound the full gzip stream, including skipped tar members and padding."""

    def __init__(self, stream):
        self.stream = stream
        self.remaining = 128 * MIB

    def read(self, count):
        data = self.stream.read(min(count, self.remaining + 1))
        self.remaining -= len(data)
        if self.remaining < 0:
            raise ValueError("Oversized expanded Rust archive")
        return data


def read_archive(path, key, pin):
    raw = checked_file(path, 64 * MIB)
    if sha256(raw).hexdigest() != pin:
        raise ValueError(f"Rust archive differs from the locked checksum for {key}")
    notices = {}
    try:
        with gzip.GzipFile(fileobj=io.BytesIO(raw), mode="rb") as packed:
            bounded = LimitedReader(packed)
            with tarfile.open(fileobj=bounded, mode="r|") as archive:
                for member in archive:
                    if member.isdir() or not member.name.startswith(key + "/"):
                        continue
                    name = member.name[len(key)+1:]
                    if not selected(name):
                        continue
                    if not member.isfile() or not 0 < member.size <= MIB or name in notices:
                        raise ValueError(f"Expected unique regular notice files in {key}")
                    data = archive.extractfile(member).read(member.size + 1)
                    if len(data) != member.size:
                        raise ValueError(f"Incomplete notice in {key}")
                    notices[name] = text_bytes(data)
            while bounded.read(64 * 1024):
                pass
    except (EOFError, gzip.BadGzipFile, tarfile.TarError) as error:
        raise ValueError(f"Invalid Rust archive for {key}") from error
    return notices


def collect(source, cargo_home, *, extra_cache=None, require_all=False):
    locked = packages(source)
    directories = list(caches(cargo_home, extra_cache))
    texts, missing, without = {}, [], []
    size = 0
    for key, pin in sorted(locked.items()):
        entries = None
        for directory in directories:
            path = directory / (key + ".crate")
            if os.path.lexists(path):
                # Check every matching cache entry. A second valid copy cannot
                # make a modified archive trustworthy.
                entries = read_archive(path, key, pin)
        if entries is None:
            missing.append(key)
            if key != POSTCARD:
                continue
            # A path dependency may never have been downloaded by Cargo.
            local = source / "crates/core/vendor" / POSTCARD
            if local.resolve() != local.absolute():
                raise ValueError("Linked postcard mirror")
            entries = {f: text_bytes(checked_file(local / f, MIB))
                       for f in ("LICENSE-APACHE", "LICENSE-MIT")}
        if not entries:
            without.append(key)
        for name, data in entries.items():
            if data not in texts:
                size += len(data)
                if size > 32 * MIB:
                    raise ValueError("Oversized Rust notice inventory")
            texts.setdefault(data, set()).add(f"{key} {name}")
    if require_all and missing:
        raise ValueError(f"Missing {len(missing)} locked Rust archives, starting with {missing[0]}")
    result = bytearray()
    for data, names in sorted(texts.items(), key=lambda item: sorted(item[1])):
        result.extend(("\n" + "\n".join(sorted(names)) + "\n\n").encode())
        result.extend(data)
        result.extend(b"\n")
    return bytes(result), {
        "archives_sha256": sha256((json.dumps(locked, sort_keys=True, separators=(",", ":")) + "\n").encode()).hexdigest(),
        "packages": len(locked), "archives": len(locked) - len(missing),
        "notices": sum(map(len, texts.values())), "unique_texts": len(texts),
        "missing": missing, "without_notice": without, "sha256": sha256(result).hexdigest(),
    }


def options(parser):
    parser.add_argument("--extra-notice-cache", type=Path,
                        help="Additional flat directory of locked .crate archives, read only")
    parser.add_argument("--require-all-archives", action="store_true",
                        help="Require notice inventory for every locked target including optional platforms")
    parser.add_argument("--require-upstream", action="store_true",
                        help="Require every pinned supplemental notice text from the additional cache")


def cargo_home():
    return Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    options(parser)
    parser.add_argument("--check", type=Path, help="Compare a package's licenses directory with this checkout")
    args = parser.parse_args()
    source = HERE.parent
    content, report = collect(source, cargo_home(), extra_cache=args.extra_notice_cache,
                              require_all=args.require_all_archives)
    supplement = notice_sources.render(source, report, args.extra_notice_cache, strict=args.require_upstream)
    if args.check:
        for label, filename in LOCKS.items():
            if checked_file(args.check / (label + "-Cargo.lock"), 8 * MIB) != (source / filename).read_bytes():
                parser.error(f"The {label} lock differs from the checkout")
        if checked_file(args.check / "rust-dependencies.txt", 40 * MIB) != content:
            parser.error("The installed Rust notices differ from this source and cache inventory")
        if checked_file(args.check / "rust-upstream.txt", 8 * MIB) != supplement:
            parser.error("The installed supplemental notices differ from the reviewed sources")
    print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
