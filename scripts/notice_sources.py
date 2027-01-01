"""Account for locked crates lacking a selected notice in the published archive."""
from hashlib import sha256
import json
import re

HEX = re.compile("[a-f0-9]{64}")
INDEX = "packaging/rust-upstream.json"


def unique(pairs):
    data = dict(pairs)
    if len(data) != len(pairs):
        raise ValueError("Duplicate Rust notice source")
    return data


def catalog(root):
    data = json.loads((root / INDEX).read_bytes(), object_pairs_hook=unique)
    if (set(data) != {"format", "archives_sha256", "sources", "review"}
            or type(data["format"]) is not int or data["format"] != 1
            or not HEX.fullmatch(data["archives_sha256"])):
        raise ValueError("Unknown Rust notice source inventory")
    seen = set()
    for source in data["sources"]:
        if (set(source) != {"repo", "revision", "crates", "files"}
                or not re.fullmatch(r"[a-zA-Z0-9_-]+/[a-zA-Z0-9_-][a-zA-Z0-9_.-]*", source["repo"])
                or not re.fullmatch("[a-f0-9]{40}", source["revision"])
                or not source["crates"] or not source["files"]):
            raise ValueError("Expected a specific upstream revision and package list")
        for name, pin in source["files"].items():
            if (name not in {"LICENSE", "LICENCE", "LICENSE.md", "LICENSE-APACHE",
                             "LICENSE-MIT", "COPYRIGHT"} or not HEX.fullmatch(pin)):
                raise ValueError("Expected a pinned upstream notice")
    for crates in [data["review"], *(r["crates"] for r in data["sources"])]:
        for key, declared in crates.items():
            if (key in seen or not re.fullmatch(r"[A-Za-z0-9_+.-]{1,201}", key)
                    or not re.fullmatch(r"[A-Za-z0-9()/.+ -]{1,160}", declared)):
                raise ValueError("Invalid Rust notice declaration")
            seen.add(key)
    return data


def links(data):
    for row in data["sources"]:
        for name, pin in sorted(row["files"].items()):
            yield f"https://raw.githubusercontent.com/{row['repo']}/{row['revision']}/{name}", pin


def urls(root):
    # Identical documents at different revisions need only one download.
    return {pin: url for url, pin in links(catalog(root))}


def render(root, report, cache=None, *, strict=False):
    data = catalog(root)
    if data["archives_sha256"] != report["archives_sha256"]:
        raise ValueError("Review the upstream notice list after changing Rust dependencies")
    crates = set(data["review"])
    for row in data["sources"]:
        crates.update(row["crates"])
    if crates.difference(report["missing"]) != set(report["without_notice"]):
        raise ValueError("The crates without notice files differ from the reviewed selection")
    lines = [
        "Additional Rust notice sources", "",
        "These crates declare terms in Cargo.toml but lack a selected archive notice.",
        "The revisions below come from the archives. Check the upstream terms and",
        "any component-specific exceptions before distributing a build.", "",
        "Requires separate review",
    ]
    for key, declared in sorted(data["review"].items()):
        lines.append(f"  {key}  [{declared}]")
    for row in data["sources"]:
        lines.extend(["", f"https://github.com/{row['repo']}/tree/{row['revision']}"])
        for key, declared in sorted(row["crates"].items()):
            lines.append(f"  {key}  [{declared}]")
        for filename, pin in sorted(row["files"].items()):
            lines.append(f"  {filename}  SHA-256 {pin}")

    missing, contents = [], []
    for pin in sorted({pin for _, pin in links(data)}):
        path = cache / (pin + ".txt") if cache is not None else None
        if path is None or (not path.is_symlink() and not path.exists()):
            missing.append(pin)
            continue
        if cache.is_symlink() or path.is_symlink() or not path.is_file():
            raise ValueError("Expected a regular supplemental notice")
        with path.open("rb") as stream:
            raw = stream.read(65537)
        if not 0 < len(raw) <= 65536 or b"\x00" in raw or sha256(raw).hexdigest() != pin:
            raise ValueError("Upstream notice differs from the pinned file")
        raw.decode("utf-8")
        contents.append(f"\nSHA-256 {pin}\n\n".encode() + raw + b"\n")
    if missing:
        if strict:
            raise ValueError("Incomplete upstream notice cache. Run scripts/prepare_notices.py first.")
        lines.extend(["", "Upstream texts missing from this build", *missing])
    report.update(upstream_texts=len(contents), upstream_missing=missing,
                  separate_review=sorted(data["review"]))
    return ("\n".join(lines) + "\n").encode() + b"".join(contents)
