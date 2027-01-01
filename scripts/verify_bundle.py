#!/usr/bin/env python3
"""Pin or verify a private Core installation without running its programs.

Use this checker from a separately trusted checkout. A receipt identifies
bytes and permissions. It is not an Apple signature, an attestation of the
compiler, a chain of custody or evidence that a publisher is trustworthy.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import plistlib
import re
import stat
import sys
import tomllib

# Python -I keeps the working directory and user site off the import path.
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import package
from verify_public_source import BLOCKED_DIRS, BLOCKED_NAMES, BLOCKED_SUFFIXES, check_file, require

FORMAT = "kithrail/private-core-receipt/v1"
ROOT = HERE.parent
MIB = 1024 * 1024
MAX_RECEIPT = 2 * MIB
PROGRAMS = {"kithraild", "kithrail-vm", "kithrail-model"}
UI_LICENSES = {
    "@fontsource-variable-inter-LICENSE", "@fontsource-variable-jetbrains-mono-LICENSE",
    "@lucide-svelte-LICENSE", "@tauri-apps-api-LICENSE-APACHE-2.0",
    "@tauri-apps-api-LICENSE-MIT", "svelte-LICENSE.md",
}
TOOL_LICENSES = {name + "/" + filename for name in ("cargo", "rust-std", "rustc")
                 for filename in ("LICENSE-APACHE", "LICENSE-MIT")} | {
    "cargo/LICENSE-THIRD-PARTY", "rust-std/COPYRIGHT", "rustc/COPYRIGHT"}
LINUX_HOST = {"install-host.py", "kithrail-guest.socket", "kithrail-guest@.service", "kithraild.service"}
LICENSES = {"runtime-Cargo.lock", "models-Cargo.lock", "rust-dependencies.txt", "rust-upstream.txt",
            "guest-sources.json"}
SOURCE_LOCKS = {
    "catalog.json": "crates/inference/catalog.json",
    "licenses/runtime-Cargo.lock": "Cargo.lock",
    "licenses/models-Cargo.lock": "workers/inference/Cargo.lock",
    "licenses/mistralrs/model_build.py": "scripts/model_build.py",
    "licenses/mistralrs/lookup.rs": "workers/inference/lookup.rs",
    "licenses/candle-core/pages.rs": "workers/inference/pages.rs",
    "licenses/candle-core/arm.rs": "workers/inference/arm.rs",
    "licenses/candle-core/arm_k.rs": "workers/inference/arm_k.rs",
    "devkit-lock.json": "packaging/devkit-lock.json",
    "display-lock.json": "packaging/display-lock.json",
}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def encode(data):
    return (json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False)+"\n").encode("ascii")


def safe_root(path):
    require(os.name == "posix", "Use the Unix bundle checker on macOS or Linux")
    require(not path.is_symlink() and path.is_dir(), "Expected a real directory")
    return path.resolve(strict=True)


def entry(info, directory):
    mode = stat.S_IMODE(info.st_mode)
    require(mode & 0o7022 == 0, "Unexpected write or special permission")
    if directory:
        require(stat.S_ISDIR(info.st_mode), "Linked or non-directory entry")
    else:
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1, "Linked or non-regular file")
    return mode


def fingerprint(info):
    return info.st_dev, info.st_ino, info.st_size, info.st_ctime_ns, info.st_mtime_ns, info.st_mode


def read_file(directory, name, maximum, collect, *, header=False):
    before = os.stat(name, dir_fd=directory, follow_symlinks=False)
    mode = entry(before, False)
    require(before.st_size <= maximum, "File exceeds the package limit")
    hasher = hashlib.sha256()
    total = 0
    data = bytearray()
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    with os.fdopen(os.open(name, flags, dir_fd=directory), "rb") as stream:
        require(fingerprint(before) == fingerprint(os.fstat(stream.fileno())), "File changed before inspection")
        while chunk := stream.read(MIB):
            total += len(chunk)
            require(total <= before.st_size, "Growing file")
            hasher.update(chunk)
            if collect:
                data.extend(chunk)
            elif header and len(data) < 64:
                # Check the architecture from the same open file that was hashed.
                data.extend(chunk[:64-len(data)])
        require(fingerprint(before) == fingerprint(os.fstat(stream.fileno())) and total == before.st_size,
                "File changed during inspection")
    return {"mode": mode, "bytes": total, "sha256": hasher.hexdigest()}, bytes(data)


def inventory(root, *, source=False):
    """Descriptor-relative traversal, bounded reads and no followed links."""
    files, directories, metadata, seen = {}, {}, {}, set()
    budget = (128 if source else 16 * 1024) * MIB
    count = 0
    allowed, folders = set(), set()
    if not source:
        weights = [m["file"] for m in json.loads((ROOT / SOURCE_LOCKS["catalog.json"]).read_bytes())["value"]]
        for mac in (True, False):
            paths, parents, _ = layout(mac, False, True, True, weights)
            allowed.update(paths)
            folders.update(parents)

    def visit(fd, prefix):
        nonlocal budget, count
        info = os.fstat(fd)
        directories[prefix or "."] = entry(info, True)
        for component in sorted(os.listdir(fd)):
            count += 1
            name = prefix+"/"+component if prefix else component
            require(count <= 4096 and len(name) <= 400 and name.count("/") <= 24,
                    "Unexpected number or depth of entries")
            require(component.isascii() and component.isprintable() and "\\" not in component
                    and name.lower() not in seen, "Invalid or ambiguous name")
            seen.add(name.lower())
            observed = os.stat(component, dir_fd=fd, follow_symlinks=False)
            if source:
                leaf = component.lower()
                require(leaf not in BLOCKED_DIRS | BLOCKED_NAMES and not leaf.startswith(".env")
                        and PurePosixPath(leaf).suffix not in BLOCKED_SUFFIXES,
                        "Use a clean source export without private data or build outputs")
            else:
                require(name in (folders if stat.S_ISDIR(observed.st_mode) else allowed),
                        "Unexpected package entry")
            if stat.S_ISDIR(observed.st_mode):
                child = os.open(component, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY, dir_fd=fd)
                try:
                    require(fingerprint(os.fstat(child)) == fingerprint(observed), "Directory changed")
                    visit(child, name)
                finally:
                    os.close(child)
                continue
            collect = source or component in {"Info.plist", "image.json", "local-backend", "tools.lock"}
            header = not source and (prefix == "bin" or name in {"host/kithrail-vm", "host/image/kernel"})
            maximum = 16 * MIB if collect else 5 * 1024 * MIB
            item, data = read_file(fd, component, min(maximum, budget), collect, header=header)
            budget -= item["bytes"]
            if source:
                mode = b"100755" if item["mode"] & 0o111 else b"100644"
                check_file(name, mode, data, set())
                if name == "Cargo.toml":
                    metadata[name] = data
            elif collect or header:
                metadata[name] = data
            files[name] = item
        require(fingerprint(info) == fingerprint(os.fstat(fd)), "Directory changed during inspection")

    base = os.open(safe_root(root), os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
    try:
        visit(base, "")
    finally:
        os.close(base)
    return files, directories, metadata


def source_inventory(root):
    files, _, values = inventory(root, source=True)
    version = tomllib.loads(values["Cargo.toml"].decode("utf-8"))["workspace"]["package"]["version"]
    require(version == package.VERSION, "Source and checker versions differ")
    # Source exports on different Unix systems can have different read masks.
    tree = {key: [v["sha256"], bool(v["mode"] & 0o111)] for key, v in files.items()}
    return files, {"files": len(tree), "sha256": digest(encode(tree))}

def layout(mac, headless, tool_disk, display, weights):
    resources = "Contents/Resources/kithrail/" if mac else "share/kithrail/"
    programs = "Contents/MacOS/" if mac else "bin/"
    guest = resources+"image/" if mac else "host/image/"
    expected = {resources+p for p in package.reference_files()}
    expected.update(resources+"licenses/"+p for p in LICENSES)
    expected.update(resources+p for p in ("catalog.json", "local-backend",
        "licenses/mistralrs/model_build.py", "licenses/mistralrs/lookup.rs"))
    required_bins = {programs+name for name in PROGRAMS}
    if not headless:
        required_bins.add(programs+("Kithrail" if mac else "kithrail-desktop"))
        expected.update(resources+"licenses/"+p for p in UI_LICENSES)
    if mac:
        expected.update(("Contents/Info.plist", "Contents/_CodeSignature/CodeResources",
                         "Contents/Resources/Kithrail.icns", resources+"licenses/candle-core/pages.rs",
                         resources+"licenses/candle-core/arm.rs",
                         resources+"licenses/candle-core/arm_k.rs"))
    else:
        required_bins.add("host/kithrail-vm")
        expected.update("host/"+name for name in LINUX_HOST)
        if not headless:
            expected.update(("share/icons/hicolor/512x512/apps/kithrail.png",
                             "share/applications/kithrail.desktop"))
    expected.update(required_bins)
    expected.update(resources+"models/"+name for name in weights)
    expected.update(guest+p for p in ("kernel", "initramfs.gz", "image.json"))
    if tool_disk:
        expected.update((guest+"tools.ext4", resources+"tools.lock", resources+"devkit-lock.json"))
        expected.update(resources+"licenses/tools/"+p for p in TOOL_LICENSES)
        if display:
            expected.add(resources+"display-lock.json")
    parents = {str(d) for name in expected for d in PurePosixPath(name).parents}
    return expected, parents, required_bins


def native_payload(files, dirs, values, source):
    mac = "Contents/Info.plist" in files
    headless = not mac and "bin/kithrail-desktop" not in files
    resources = "Contents/Resources/kithrail/" if mac else "share/kithrail/"
    guest = resources+"image/" if mac else "host/image/"
    image = json.loads(values[guest+"image.json"])
    arch = image["arch"]
    require(isinstance(arch, str) and arch in package.ELF_MACHINES, "Unsupported guest architecture")
    if mac:
        info = plistlib.loads(values["Contents/Info.plist"])
        require(arch == "aarch64" and info["CFBundleIdentifier"] == "com.kithraillabs.kithrail"
                and info["CFBundleExecutable"] == "Kithrail"
                and info["CFBundleShortVersionString"] == package.VERSION
                and info.get("CFBundleVersion") == package.apple_build(),
                "Unexpected app identifier, executable, version or build counter")
        if source is not None:
            require(source.get(package.APPLE_CONFIG, {}).get("sha256") ==
                    digest((ROOT / package.APPLE_CONFIG).read_bytes()),
                    "Desktop configuration differs from the trusted checker")
    else:
        require(files["host/kithrail-vm"]["sha256"] == files["bin/kithrail-vm"]["sha256"],
                "Guest helpers differ")
        package.check_linux_header(values[guest+"kernel"], arch, "kernel", kernel=True)
    backend = values[resources+"local-backend"]
    require(backend == b"cpu\n" or (mac and backend == b"metal\n")
            or (not mac and arch == "x86_64" and backend == b"cuda\n"), "Unexpected inference backend")

    # Read expected model identities from the independent checker, never the
    # potentially substituted catalog inside the package under examination.
    trusted = (ROOT / SOURCE_LOCKS["catalog.json"]).read_bytes()
    require(files[resources+"catalog.json"]["sha256"] == digest(trusted), "Wrong model catalog")
    catalog = {m["name"]: m for m in json.loads(trusted)["value"]}
    supplied = []
    for key in package.LOCAL_TEAM:
        model = catalog[key]
        path = resources+"models/"+model["file"]
        if path in files:
            supplied.append(key)
            require(files[path]["bytes"] == model["bytes"] and files[path]["sha256"] == model["sha256"],
                    "Model bytes differ from the trusted catalog")
    require(tuple(supplied) in ((), package.LOCAL_TEAM[:1], package.LOCAL_TEAM),
            "Partial or unsupported local team")

    require(image["version"] == image["source_layer"] ==
            image["protected_inputs"] == 1 and image["kernel_sha256"] == files[guest+"kernel"]["sha256"]
            and image["initrd_sha256"] == files[guest+"initramfs.gz"]["sha256"], "Guest image mismatch")
    tool_disk = image["tools_sha256"] is not None
    display = tool_disk and "display" in image["toolchains"]
    expected, parents, required_bins = layout(mac, headless, tool_disk, display,
                                            [catalog[key]["file"] for key in supplied])
    require(set(files) == expected and set(dirs) == parents,
            "Unexpected, omitted or unsupported files or directories")
    for name in required_bins:
        require(files[name]["mode"] & 0o100 and files[name]["bytes"], "Missing native executable")
        if not mac:
            package.check_linux_header(values[name], arch, name)
    executable = required_bins | {"host/install-host.py"} | {
        resources+p for p in package.reference_files() if p.endswith(".py")}
    require(all(not entry["mode"] & 0o111 or name in executable for name, entry in files.items()),
            "Unexpected executable in package")
    if tool_disk:
        lock = json.loads(values[resources+"tools.lock"])
        tools = {"bash", "cc", "git", "make", "openssl-static", "python3", "rust"}
        if display:
            tools.add("display")
        require(set(image["toolchains"]) == tools and lock["toolchains"] == image["toolchains"]
                and lock["arch"] == arch and lock["version"] == 1
                and image["tools_sha256"] == files[guest+"tools.ext4"]["sha256"]
                and image["tool_lock_sha256"] == files[resources+"tools.lock"]["sha256"],
                "Unsupported or mismatched guest tool layer")
        for name in TOOL_LICENSES:
            path = resources+"licenses/tools/"+name
            require(lock["files"]["share/licenses/"+name]["sha256"] == files[path]["sha256"],
                    "Tool license mismatch")
    if source is not None:
        mappings = {resources+k: v for k, v in SOURCE_LOCKS.items() if resources+k in expected}
        mappings.update({resources+k: k for k in package.reference_files() if not k.endswith(".md")})
        if not mac:
            mappings.update({"host/"+k: "packaging/linux/"+k for k in LINUX_HOST})
        for name, key in mappings.items():
            require(files[name]["sha256"] == source[key]["sha256"], "Packaged source reference or lock differs")
    return {"version": package.VERSION, "target": ("macos-" if mac else "linux-")+arch,
            "headless": headless, "backend": backend.decode("ascii").strip(), "weights": supplied}


def inspect(root, source):
    files, dirs, values = inventory(root)
    profile = native_payload(files, dirs, values, source)
    return {"profile": profile, "files": files, "directories": dirs}


def separate(bundle, receipt, source):
    parent = safe_root(receipt.parent)
    for path in (bundle, source):
        if path is not None:
            require(not parent.is_relative_to(safe_root(path)), "Keep the receipt outside both trees")
    if source is not None:
        a, b = safe_root(bundle), safe_root(source)
        require(not a.is_relative_to(b) and not b.is_relative_to(a), "Keep the bundle separate from the source")


def create(bundle, receipt, source):
    separate(bundle, receipt, source)
    require(not os.path.lexists(receipt), "Choose a new receipt path")
    files, revision = source_inventory(source)
    body = inspect(bundle, files)
    raw = encode({"format": FORMAT, "source": revision, "payload": body})
    require(len(raw) <= MAX_RECEIPT, "Receipt too large")
    with os.fdopen(os.open(receipt, os.O_CREAT | os.O_WRONLY | os.O_NOFOLLOW | os.O_EXCL, 0o600), "wb") as out:
        out.write(raw)
        out.flush()
        os.fsync(out.fileno())
    return {"receipt_sha256": digest(raw), "source": revision, "profile": body["profile"],
            "files": len(body["files"]), "private_test_only": True}


def verify(bundle, receipt, expected, source=None):
    require(re.fullmatch("[a-f0-9]{64}", expected), "Independently trusted SHA-256 required")
    separate(bundle, receipt, source)
    parent = os.open(receipt.parent, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
    try:
        info, raw = read_file(parent, receipt.name, MAX_RECEIPT, True)
    finally:
        os.close(parent)
    require(info["sha256"] == expected, "Receipt differs from its independent pin")
    record = json.loads(raw)
    require(encode(record) == raw and set(record) == {"format", "payload", "source"}
            and record["format"] == FORMAT, "Unsupported receipt")
    files = None
    if source is not None:
        files, revision = source_inventory(source)
        require(record["source"] == revision, "Source differs from the recorded export")
    actual = inspect(bundle, files)
    require(encode(actual) == encode(record["payload"]), "Package files or permissions changed")
    return {"integrity_verified": True, "source_checked": source is not None,
            "publisher_authenticated": False, "files": len(actual["files"]),
            "profile": actual["profile"], "receipt_sha256": expected}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    for action in ("create", "verify"):
        command = commands.add_parser(action)
        command.add_argument("--bundle", type=Path, required=True)
        command.add_argument("--receipt", type=Path, required=True)
        command.add_argument("--source", type=Path, required=action == "create",
                             help="A clean source export outside the package, without .git or build output")
        if action == "verify":
            command.add_argument("--sha256", required=True, help="Pin obtained independently of the bundle")
    args = parser.parse_args()
    try:
        if args.action == "create":
            result = create(args.bundle, args.receipt, args.source)
        else:
            result = verify(args.bundle, args.receipt, args.sha256, args.source)
        print(json.dumps(result, sort_keys=True))
    except ValueError as error:
        if type(error) is ValueError:
            parser.error(str(error))
        parser.error("Invalid receipt, source or installation metadata")
    except (OSError, KeyError, TypeError, RecursionError, plistlib.InvalidFileException):
        parser.error("Expected a complete standard release package with safe regular files")


if __name__ == "__main__":
    main()
