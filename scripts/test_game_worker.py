#!/usr/bin/env python3
"""Run the pinned, committed game inside a disposable x86 TCG guest.

The ordinary daemon has no emulator execution path. An opt-in Rust test drives
the usual source and validation protocols through a test-only virtio relay.
"""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
from build_guest import Cpio, SUMS, VERSION

def checksum(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()

def prepare(args,work):
    iso=args.cache/f"alpine-virt-{VERSION}-x86_64.iso"
    if checksum(iso)!=SUMS["x86_64"][0]:
        raise ValueError("Unexpected kernel image")
    manifest=json.loads((args.image/"image.json").read_text())
    if manifest.get("source_layer")!=1 or manifest["arch"]!="x86_64":
        raise ValueError("Build a current x86 pilot appliance first")
    if args.capture and args.suite != "gameplay-cases" and manifest.get("display_cue") != 1:
        raise ValueError("Use an updated guest with scene-specific display capture")
    for path,field in (("tools.ext4","tools_sha256"),("initramfs.gz","initrd_sha256"),("kernel","kernel_sha256")):
        source=args.image/path
        if source.is_symlink() or checksum(source)!=manifest[field]:
            raise ValueError("Unexpected guest image content in "+path)
    binary=args.bridge.read_bytes()
    if binary[:4]!=b"\x7fELF" or binary[18:20]!=b"\x3e\x00":
        raise ValueError("Use a Linux x86-64 fixture_bridge executable")
    for name in ["vmlinuz-virt","modloop-virt"]:
        with (work/name).open("xb") as out:
            subprocess.run([shutil.which("bsdtar") or "tar","-xOf",iso,"boot/"+name],stdout=out,check=True)
    subprocess.run([shutil.which("7zz") or "7z","e","-y","-r","modloop-virt","vsock_loopback.ko"],
                   cwd=work,check=True,stdout=subprocess.DEVNULL)
    overlay=Cpio()
    overlay.write(".tcg-test",b"x86",stat.S_IFREG|0o400)
    overlay.write("fixture-bridge",binary,stat.S_IFREG|0o700)
    overlay.write("test-loop.ko",(work/"vsock_loopback.ko").read_bytes(),stat.S_IFREG|0o600)
    overlay.write("test-init",b"""#!/bin/sh
set -eu
(
    while [ ! -d /sys/module/vmw_vsock_virtio_transport ]; do /bin/sleep 0.1; done
    /bin/insmod /test-loop.ko
    i=0
    while [ "$i" -lt 200 ]; do
        for port in /dev/vport*p1; do
            if [ -c "$port" ]; then exec /fixture-bridge; fi
        done
        /bin/sleep 0.1
        i=$((i+1))
    done
    exec /fixture-bridge
) &
exec /init
""",stat.S_IFREG|0o700)
    (work/"boot.gz").write_bytes((args.image/"initramfs.gz").read_bytes()+overlay.finish())

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for path in ["cache","image","bridge","repositories"]:
        parser.add_argument("--"+path,required=True,type=lambda v:Path(v).resolve(strict=True))
    parser.add_argument("--suite",choices=["probe","index","game","native","gameplay","all","menu","menu-entry","worktable","scenery","scenery-gameplay","gameplay-cases"],default="probe")
    parser.add_argument("--optimize-game",action="store_true",
                        help="Use Rust release optimization level 1 for slower builds and more representative timing checks.")
    parser.add_argument("--capture",type=Path,
                        help="Save a new PNG under TMPDIR. gameplay-cases exports an untrusted menu diagnostic only. Other suites capture the guest display.")
    args=parser.parse_args()
    if args.optimize_game and args.suite in ("probe", "index", "game"):
        parser.error("--optimize-game requires a suite that builds the native game")
    if args.suite in ("menu","menu-entry") and not args.capture:
        parser.error("The menu suite needs --capture and an unused temporary PNG path")
    if args.suite in ("scenery","scenery-gameplay"):
        print("Testing an unpublished proposal for the scenery preset assertion. This is not the project baseline.", flush=True)
    if args.suite == "worktable":
        if args.capture:
            parser.error("The worktable comparison is headless")
        print("Comparing original entry with two movement trials. Every original failure remains blocking.", flush=True)
    if args.suite == "gameplay-cases":
        print("Running individual gameplay checks in a read-only diagnostic project. Failures remain blocking.",flush=True)
    if args.capture:
        capture=args.capture.absolute()
        if ".." in capture.parts or capture.parent.resolve(strict=True) != capture.parent:
            parser.error("Choose a canonical path without symlinks or parent traversal")
        base=Path(tempfile.gettempdir()).resolve(strict=True)
        if (args.suite in ("index","game") or not capture.parent.resolve(strict=True).is_relative_to(base)
                or not capture.parent.is_dir() or os.path.lexists(capture)
                or capture.suffix!=".png" or "," in str(capture)):
            parser.error("Choose an unused .png in a private temporary directory and a suite that builds the game or probe")
    emulator=shutil.which("qemu-system-x86_64")
    if not emulator:parser.error("Install QEMU for x86-64")
    if not os.getenv("CARGO_TARGET_DIR"):parser.error("Set a temporary CARGO_TARGET_DIR outside the checkout")
    with tempfile.TemporaryDirectory(prefix="kr-game-guest-") as scratch:
        work=Path(scratch).resolve()
        prepare(args,work)
        env=dict(os.environ,KITHRAIL_GAME_PROBE=str(work),KITHRAIL_PILOT=str(args.repositories),
                 KITHRAIL_X86_TOOLS=str(args.image/"tools.ext4"),KITHRAIL_X86_SUITE=args.suite,
                 KITHRAIL_QEMU=emulator,KITHRAIL_X86_OPTIMIZE="1" if args.optimize_game else "0")
        env.pop("KITHRAIL_TEST_CAPTURE",None)
        if args.capture:
            env["KITHRAIL_TEST_CAPTURE"]=str(capture)
        cmd=["cargo","test","--release","--offline","--locked","-p","kithrail-isolation","--lib",
             "emulated::pinned_game","--","--ignored","--nocapture"]
        try:
            subprocess.run(cmd,env=env,cwd=Path(__file__).resolve().parents[1],check=True)
        except subprocess.CalledProcessError:
            console=work/"console.log"
            if console.exists():
                text = console.read_bytes().decode(errors="replace")
                print("Guest diagnostics",re.sub(r"kithrail\.key=[a-f0-9]+","kithrail.key=<private>",text)[-2048:])
            raise

if __name__=="__main__":main()
