"""Embedded in the reviewed ProjectSpec. Runs inside a networkless task VM."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib


def inventory(lock):
    packages = tomllib.loads(lock.read_text())["package"]
    return {(p["name"], p["version"], p.get("source"), p.get("checksum")) for p in packages}


def reduced_manifest(root, targets):
    source = (root / "Cargo.toml").read_text()
    workspace = tomllib.loads(source)["workspace"]
    if (workspace["members"] != ["crates/*", "desktop/src-tauri"]
            or workspace["default-members"] != ["crates/kithraild", "crates/guest"]):
        raise ValueError("Review workspace membership before testing this revision")
    lines = source.splitlines()
    for i, line in enumerate(lines):
        if line.startswith(("members = ", "default-members = ")):
            lines[i] = line.split(" = ")[0] + " = " + repr(targets)
    updated = "\n".join(lines) + "\n"
    current = tomllib.loads(updated)["workspace"]
    if current["members"] != targets or current["default-members"] != targets:
        raise ValueError("Unexpected workspace layout")
    return updated


def workspace_packages(runtime):
    # Cargo resolves local dependency manifests for every target, even
    # when the selected guest can only compile the Linux implementation.
    packages = ["core", "scheduler", "protocol", "project", "avatar", "windows"]
    if runtime:
        packages.extend(["identity", "claude-code", "inference", "isolation", "providers", "publisher",
                         "store", "supervision", "sync", "runtime"])
    return packages


def check():
    root = Path.cwd()
    runtime = sys.argv[1:] == ["runtime"]
    if sys.argv[1:] and not runtime:
        raise ValueError("Unexpected development scope")
    packages = workspace_packages(runtime)
    targets = ["crates/" + name for name in packages]
    manifest = reduced_manifest(root, targets)
    with tempfile.TemporaryDirectory(prefix="kithrail-test-", dir=root) as directory:
        suite = Path(directory)
        for folder in targets + ["examples"]:
            shutil.copytree(root / folder, suite / folder)
        files = ["scripts/check_threads.rs", "Cargo.lock"]
        if runtime:
            shutil.copytree(root / "packaging/licenses", suite / "packaging/licenses")
            files.extend("scripts/guest-" + name for name in
                         ("loopback-test.py", "approach.gd", "clock.gd", "entry.gd"))
        else:
            files.append("crates/providers/src/threads.rs")
        for name in files:
            (suite / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(root / name, suite / name)
        (suite / "Cargo.toml").write_text(manifest)
        env = dict(os.environ, CARGO_BUILD_JOBS="2", CARGO_NET_OFFLINE="true",
                   CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0",
                   CARGO_INCREMENTAL="0", CARGO_TARGET_DIR=str(suite / "target"))
        if runtime:
            env.update(OPENSSL_DIR="/opt/tools/openssl", OPENSSL_STATIC="1", OPENSSL_NO_VENDOR="1")
            # The Rust musl target links with lld and compiler-builtins. GCC's
            # out-of-line ARM atomics require libgcc when compiling vendored C.
            if os.uname().machine == "aarch64":
                env["CFLAGS"] = (env.get("CFLAGS", "") + " -mno-outline-atomics").strip()
        subprocess.run(["cargo", "metadata", "--offline", "--format-version", "1"],
                       cwd=suite, env=env, stdout=subprocess.DEVNULL, check=True)
        selected = inventory(suite / "Cargo.lock")
        if not selected <= inventory(root / "Cargo.lock"):
            raise ValueError("A dependency differs from the approved lock")
        print("Kithrail development", len(targets), "crates,", len(selected), "locked packages", flush=True)
        command = ["cargo", "test", "--workspace", "--offline", "--frozen", "--tests"]
        if runtime:
            command.extend(["--quiet", "--no-fail-fast"])
        try:
            subprocess.run([*command, "--", "--test-threads=1"], cwd=suite, env=env, check=True)
        finally:
            print("Guest disk remaining after tests:", shutil.disk_usage(suite).free // (1 << 20), "MiB",
                  flush=True)
        print("Passed workspace checks for", ", ".join(packages), flush=True)


if __name__ == "__main__":
    check()
