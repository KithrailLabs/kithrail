#!/usr/bin/env python3
"""Inspect or install the root-owned Linux virtualization service.

Run from a reviewed, root-owned copy of the host kit on the Linux machine.
Supply unpacked, independently verified, matching Firecracker and jailer
executables. This command will not download or start any executable it receives.
"""
import argparse
import grp
import hashlib
import json
import os
from pathlib import Path
import platform
import pwd
import re
import shutil
import stat
import subprocess
import tempfile

KIT = Path(__file__).resolve().parent
BIN = Path("/usr/local/libexec/kithrail")
IMAGE = Path("/var/lib/kithrail/image")
JAILS = Path("/var/lib/kithrail/jails")
UNITS = Path("/etc/systemd/system")
CONFIG = Path("/etc/kithrail/jailer.json")
CEILINGS = IMAGE/"host-limits.json"


def require(value, reason):
    if not value:
        raise ValueError(reason)


def verify_file(path, expected=None, executable=False):
    require(path.is_file() and not path.is_symlink(), f"Missing regular file {path}")
    with path.open("rb") as source:
        if executable:
            header = source.read(20)
            require(header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\x3e\0",
                    f"Expected Linux x86-64 binary at {path}")
            source.seek(0)
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    if expected is not None:
        require(re.fullmatch("[0-9a-f]{64}", expected) and digest == expected,
                f"Checksum mismatch for {path}")
    return digest


def payloads(args):
    manifest_path = KIT / "image/image.json"
    manifest = json.loads(manifest_path.read_text())
    require(manifest["version"] == 1 and manifest["arch"] == "x86_64", "Incompatible guest image")
    require(1000 <= args.uid_start <= 2_000_000_000 and 1 <= args.slots <= 8, "Invalid jail UID pool")
    require(1 <= args.cores <= 32 and 256 <= args.memory_mib <= 131072 and 64 <= args.disk_mib <= 524288,
            "Invalid VM resource limits")
    require(5 <= args.seconds <= 21600 and 8 <= args.pids <= 4096, "Invalid time or process limit")
    limits = dict(cores=args.cores, memory_mib=args.memory_mib, disk_mib=args.disk_mib, pids=args.pids,
                  seconds=args.seconds, min_free_mib=2048, transfer_mib=args.disk_mib, download_mib=0)
    policy = dict(uid_start=args.uid_start, slots=args.slots, limits=limits,
                  kernel_sha256=manifest["kernel_sha256"], initrd_sha256=manifest["initrd_sha256"],
                  tools_sha256=manifest.get("tools_sha256"))
    inputs = [
        (args.firecracker, BIN/"firecracker", args.firecracker_sha256, 0o755),
        (args.jailer, BIN/"jailer", args.jailer_sha256, 0o755),
        (KIT/"kithrail-vm", BIN/"kithrail-vm", None, 0o755),
        (manifest_path, IMAGE/"image.json", None, 0o444),
        (KIT/"image/kernel", IMAGE/"kernel", policy["kernel_sha256"], 0o444),
        (KIT/"image/initramfs.gz", IMAGE/"initramfs.gz", policy["initrd_sha256"], 0o444),
    ]
    if policy["tools_sha256"]:
        inputs.append((KIT/"image/tools.ext4", IMAGE/"tools.ext4", policy["tools_sha256"], 0o444))
    for name in ["kithrail-guest.socket", "kithrail-guest@.service"]:
        inputs.append((KIT/name, UNITS/name, None, 0o644))
    return [(src, dst, verify_file(src, expected, mode == 0o755), mode)
            for src, dst, expected, mode in inputs], policy


def trusted(path):
    for component in [*reversed(path.parents), path]:
        metadata = component.lstat()
        require(metadata.st_uid == 0 and not stat.S_ISLNK(metadata.st_mode) and not metadata.st_mode & 0o022,
                f"Use root-owned files and directories without writable group or public access at {component}")


def preflight(args, files):
    require(platform.system() == "Linux" and platform.machine() == "x86_64", "Requires Linux x86-64")
    require(os.geteuid() == 0, "Root is required to verify the privileged installation paths")
    require(Path("/dev/kvm").is_char_device(), "KVM is required")
    controllers = Path("/sys/fs/cgroup/cgroup.controllers").read_text().split()
    require(set(["cpu", "pids", "memory"]).issubset(controllers), "Requires cgroups v2 with CPU, memory and pids")
    require(Path("/run/systemd/system").is_dir(), "Requires systemd socket activation")
    trusted(Path(__file__).absolute())
    trusted(UNITS)
    group = grp.getgrnam("kithrail")
    require(group.gr_gid != 0, "Use a dedicated non-root group named kithrail")
    for uid in range(args.uid_start, args.uid_start + args.slots):
        for entry in [pwd.getpwuid, grp.getgrgid]:
            try:
                entry(uid)
            except KeyError:
                continue
            raise ValueError(f"UID or GID {uid} is already assigned")
    for name in ["/etc/subuid", "/etc/subgid"]:
        if Path(name).exists():
            for line in Path(name).read_text().splitlines():
                fields = line.split(":")
                if len(fields) == 3 and fields[1].isdigit() and fields[2].isdigit():
                    start, length = map(int, fields[1:])
                    require(start+length <= args.uid_start or start >= args.uid_start+args.slots,
                            f"Pool overlaps a delegated range in {name}")
    for src, _, _, _ in files:
        trusted(src.absolute())
    for dest in [dst for _, dst, _, _ in files] + [CONFIG, JAILS, IMAGE]:
        require(not os.path.lexists(dest), f"Existing installation. Refusing to overwrite {dest}")
        ancestor = next(item for item in dest.parents if item.exists())
        trusted(ancestor)
    return group.gr_gid


def write_guest_limits(path, policy):
    # Only the five resource ceilings enforced at VM launch are visible to the
    # node group. The service continues to enforce its own private policy.
    public = {key: policy["limits"][key] for key in ("cores", "memory_mib", "disk_mib", "pids", "seconds")}
    with path.open("x") as output:
        json.dump(public, output, sort_keys=True)
        output.write("\n")
        output.flush()
        os.fsync(output.fileno())
        os.fchmod(output.fileno(), 0o444)


def install(files, policy, group):
    os.umask(0o077)
    for path, mode in [(BIN, 0o755), (IMAGE, 0o750), (JAILS, 0o700), (CONFIG.parent, 0o700)]:
        for component in [*reversed(path.parents), path]:
            if not component.exists():
                component.mkdir()
                if component == IMAGE:
                    os.chown(component, 0, group)
                component.chmod(mode if component == path else 0o755)
            trusted(component)
    require(IMAGE.stat().st_dev == JAILS.stat().st_dev, "Images and jails must share one filesystem")
    for source, dest, digest, mode in files:
        with tempfile.TemporaryDirectory(dir=dest.parent) as stage:
            temp = Path(stage)/"payload"
            with source.open("rb") as src, temp.open("xb") as out:
                shutil.copyfileobj(src, out)
                out.flush()
                os.fsync(out.fileno())
            verify_file(temp, digest)
            temp.chmod(mode)
            os.link(temp, dest)
    write_guest_limits(CEILINGS, policy)
    with CONFIG.open("x") as config:
        json.dump(policy, config, indent=2)
        config.write("\n")
    subprocess.run(["/usr/bin/systemctl", "daemon-reload"], env={"PATH":"/usr/bin:/bin"}, check=True)
    print("Installed the guest service. The socket is still disabled.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["inspect", "check", "install"])
    for name in ["jailer", "firecracker"]:
        parser.add_argument("--"+name, type=Path, required=True)
        parser.add_argument("--"+name+"-sha256", required=True)
    parser.add_argument("--uid-start", type=int, required=True)
    parser.add_argument("--slots", type=int, default=2)
    parser.add_argument("--cores", type=int, default=2)
    parser.add_argument("--memory-mib", type=int, default=1024)
    parser.add_argument("--disk-mib", type=int, default=512)
    parser.add_argument("--seconds", type=int, default=600)
    parser.add_argument("--pids", type=int, default=128)
    args = parser.parse_args()
    files, policy = payloads(args)
    print(json.dumps({"files":{str(f):digest for _,f,digest,_ in files},"policy":policy},indent=2))
    if args.action != "inspect":
        group = preflight(args, files)
        if args.action == "install":
            install(files, policy, group)
        else:
            print("Host preflight passed. No files installed.")


if __name__ == "__main__":
    main()
