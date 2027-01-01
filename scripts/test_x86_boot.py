"""Exercise x86 Linux under TCG. The optional jailer check uses a test transport. KVM requires a live host."""
import argparse
import gzip
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import stat
import tempfile

from build_guest import SUMS, VERSION, Cpio, sha

MARKER = b"Kithrail ready: private disk, unprivileged worker, vsock port 20970"

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--source-probe",type=Path,help="Check the real source mount using a separate vsock loopback client in the disposable emulator overlay")
    parser.add_argument("--pilot",type=Path,help="Together with --game-probe, run selected locked tests from these pinned sibling checkouts")
    parser.add_argument("--studio",action="store_true",help="Also compile and exercise the native Studio window with the pilot")
    parser.add_argument("--game-probe",type=Path,help="Static x86-64 Linux diagnostic built from guest-game-test.rs")
    parser.add_argument("--model-probe",type=Path,help="Use a test-only guest-game-test.rs binary to check Bubblewrap")
    parser.add_argument("--benchmark",type=Path,nargs=3,metavar=("DAEMON","MODEL","WEIGHTS"),
                        help="Also run a Linux CPU model benchmark under Bubblewrap")
    parser.add_argument("--daemon", type=Path, help="Also exercise the standalone Linux daemon in a separate minimal guest")
    parser.add_argument("--desktop",type=Path,nargs=4,metavar=("PROBE","DESKTOP","DAEMON","DEBIAN"),
                        help="Also exercise Linux Tauri with guest-game-test.rs and an isolated desktop library image")
    parser.add_argument("--without-tray",action="store_true",help="Simulate a desktop without system indicator libraries in the emulated host")
    parser.add_argument("--node-only",action="store_true",help="Skip the appliance check while debugging the separate daemon")
    parser.add_argument("--verbose",action="store_true",help="Print diagnostics from the separate test daemon guest")
    parser.add_argument("--jailer-test", type=Path, nargs=3, metavar=("SERVICE", "JAILER", "PROBE"),
                        help="Check the shipped Linux launcher with upstream jailer 1.18.0 and guest-jailer-test.rs")
    args = parser.parse_args()
    if args.without_tray and not args.desktop:parser.error("--without-tray requires --desktop")
    if args.benchmark and not args.model_probe:parser.error("--benchmark requires --model-probe")
    if args.node_only and not (args.source_probe or args.jailer_test or args.daemon or args.game_probe or args.model_probe or args.desktop):
        parser.error("No guest selected")
    if args.studio and not (args.game_probe and args.pilot):
        parser.error("--studio requires --game-probe and --pilot")
    iso = args.cache / f"alpine-virt-{VERSION}-x86_64.iso"
    if sha(iso.read_bytes()) != SUMS["x86_64"][0]:
        raise ValueError("wrong Alpine boot image")
    with tempfile.TemporaryDirectory(prefix="kithrail-x86-") as name:
        tmp = Path(name)
        disk = tmp / "work.raw"
        with disk.open("xb") as handle:
            handle.truncate(64 * 1024 * 1024)
        kernel = tmp / "vmlinuz"
        kernel.write_bytes(subprocess.check_output([shutil.which("bsdtar") or "tar", "-xOf", iso, "boot/vmlinuz-virt"]))
        command = [
            "qemu-system-x86_64", "-machine", "microvm,acpi=on,auto-kernel-cmdline=on",
            "-accel", "tcg", "-cpu", "max", "-m", "512", "-no-reboot", "-display", "none",
            "-nodefaults", "-nic", "none", "-serial", "stdio", "-kernel", kernel,
            "-initrd", (args.image / "initramfs.gz").resolve(), "-append",
            "console=ttyS0 quiet loglevel=4 panic=1 random.trust_cpu=on pci=off ipv6.disable=1 "
            f"kithrail.key={secrets.token_hex(32)} kithrail.pids=128",
            "-drive", f"file={disk},if=none,format=raw,id=private", "-device", "virtio-blk-device,drive=private"
        ]
        if not args.node_only:
            appliance=command.copy()
            if args.verbose:
                index=appliance.index("-append")+1
                appliance[index]=appliance[index].replace("quiet loglevel=4","loglevel=7 earlycon=uart,io,0x3f8,115200")
            boot(appliance,tmp,MARKER,180,args.verbose)
        if args.source_probe:
            verify_sources(args,iso,command,tmp)
        if args.jailer_test:
            service, jailer, probe = (p.read_bytes() for p in args.jailer_test)
            if sha(jailer) != "ddadbaa15b5c942271a83b7040ca7259c8ccf92a9e08d44cce0b86fa407ba460":
                raise ValueError("Use upstream firecracker v1.18.0 x86-64 jailer for the verification suite")
            overlay = Cpio()
            for name in ["var", "etc/kithrail", "usr/local", "usr/local/libexec", "usr/local/libexec/kithrail"]:
                overlay.write(name, mode=stat.S_IFDIR | 0o755)
            for name, binary in [("kithrail-vm", service), ("jailer", jailer), ("firecracker", probe)]:
                if binary[:4] != b"\x7fELF" or binary[18:20] != b"\x3e\x00":
                    raise ValueError("Expected static Linux x86-64 test tools")
                overlay.write("usr/local/libexec/kithrail/" + name, binary, stat.S_IFREG | 0o755)
            # Linux does not allow pivot_root from the original initramfs.
            # Switch this test system to its own root mount, as on a Linux host.
            overlay.write("jailer-init", b"""#!/bin/sh
set -eu
mount -t tmpfs tmpfs /work
cd /work
cp -a /bin /lib /usr /etc /dev /test-jailer-only /private-marker .
mkdir var sys proc tmp
chmod 755 /work
exec /bin/busybox switch_root /work /test-jailer-only
""", stat.S_IFREG | 0o755)
            overlay.write("private-marker", b"untouched")
            overlay.write("test-jailer-only", probe, stat.S_IFREG | 0o755)
            digest = sha(b"test-image")
            policy = dict(uid_start=71001, slots=1,
                          limits=dict(memory_mib=256, disk_mib=64, min_free_mib=4, cores=1),
                          kernel_sha256=digest, initrd_sha256=digest, tools_sha256=digest)
            overlay.write("etc/kithrail/jailer.json", json.dumps(policy).encode(), stat.S_IFREG | 0o600)
            check = tmp / "jailer.gz"
            check.write_bytes((args.image/"initramfs.gz").read_bytes() + overlay.finish())
            trial = command.copy()
            trial[trial.index("-initrd")+1] = check
            trial[trial.index("-append")+1] = "console=ttyS0 quiet loglevel=4 panic=1 random.trust_cpu=on rdinit=/jailer-init pci=off ipv6.disable=1"
            boot(trial, tmp, b"Kithrail Linux launcher validated with upstream jailer", 120, args.verbose)
        if args.game_probe:
            binary=args.game_probe.read_bytes()
            if binary[:4]!=b"\x7fELF" or binary[18:20]!=b"\x3e\x00":
                raise ValueError("expected a static Linux x86-64 guest test")
            tools=(args.image/"tools.ext4").resolve(strict=True)
            raw=gzip.decompress((args.image/"initramfs.gz").read_bytes())
            original=b"exec /sbin/kithrail-guest"
            replacement=b"exec /sbin/test-game-x64"
            if raw.count(original)!=1 or len(original)!=len(replacement):
                raise ValueError("unexpected init program")
            overlay=Cpio()
            overlay.write("sbin/test-game-x64",binary,stat.S_IFREG|0o755)
            suite="guest-game-test.sh"
            if args.pilot:
                from pilot_probe import add_sources
                add_sources(overlay,args.pilot,tmp)
                suite="guest-pilot-test.sh"
                if args.studio:
                    overlay.write("sbin/probe-studio.py",Path(__file__).with_name("guest-studio-test.py").read_bytes(),stat.S_IFREG|0o644)
            overlay.write("sbin/tool-suite",Path(__file__).with_name(suite).read_bytes(),stat.S_IFREG|0o755)
            payload=tmp/"game.gz"
            payload.write_bytes(gzip.compress(raw.replace(original,replacement),mtime=0)+overlay.finish())
            probe=command.copy()
            probe[probe.index("-initrd")+1]=payload
            probe[probe.index("-m")+1]="2560"
            probe.extend(["-drive",f"file={tools},if=none,format=raw,id=tools,readonly=on","-device","virtio-blk-device,drive=tools"])
            with disk.open("r+b") as file:file.truncate((5120 if args.studio else 2048)*1048576)
            if args.pilot:
                probe.extend(["-smp","2"])
                probe[probe.index("-m")+1]="5632" if args.studio else "4096"
            boot(probe,tmp,b"Kithrail offline game layer passed",10800 if args.pilot else 1800,args.verbose)
        if args.desktop:
            from probe_dashboard import run
            run(args,command,tmp,disk,boot)
        if args.model_probe:
            from probe_inference import run
            run(args,command,tmp,disk,boot)
        if args.daemon:
            binary=args.daemon.read_bytes()
            if binary[:4]!=b"\x7fELF" or binary[18:20]!=b"\x3e\x00":
                raise ValueError("expected a static x86-64 Linux executable")
            # Never include a host daemon in the distributed task image.
            overlay=Cpio()
            overlay.write("sbin/kithraild",binary,stat.S_IFREG|0o755)
            # Deliberately stall the emulated session service. The daemon
            # must still report the real cgroup ceiling and never infer idle.
            overlay.write("usr/bin/loginctl", b"#!/bin/sh\n: > /tmp/session-probed\nexec /bin/busybox sleep 300\n",
                          stat.S_IFREG|0o755)
            overlay.write("test-init",Path(__file__).with_name("linux-node-check.sh").read_bytes(),stat.S_IFREG|0o755)
            check=tmp/"check.gz"
            check.write_bytes((args.image/"initramfs.gz").read_bytes()+overlay.finish())
            command[command.index("-initrd")+1]=check
            command[command.index("-append")+1]="console=ttyS0 earlyprintk=serial,ttyS0 panic=1 random.trust_cpu=on rdinit=/test-init pci=off ipv6.disable=1"
            command[command.index("-m")+1]="512"
            boot(command,tmp,b"Kithrail Linux node restored and verified",240,args.verbose)

def verify_sources(args,iso,command,tmp):
    image=json.loads((args.image/"image.json").read_text())
    if image.get("source_layer")!=1:raise ValueError("This guest image lacks the source layer")
    v=command.copy()
    probe=args.source_probe.read_bytes()
    if probe[:4]!=b"\x7fELF" or probe[18:20]!=b"\x3e\x00":raise ValueError("Expected x86-64 source probe")
    modloop=tmp/"loopback.sqfs"
    modloop.write_bytes(subprocess.check_output([shutil.which("bsdtar") or "tar","-xOf",iso,"boot/modloop-virt"]))
    subprocess.run([shutil.which("7zz") or "7z","e","-y","-r",modloop,"vsock_loopback.ko"],cwd=tmp,
                   stdout=subprocess.DEVNULL,check=True)
    overlay=Cpio()
    offset=v.index("-append")+1
    key=v[offset].split("kithrail.key=",1)[1].split()[0]
    overlay.write(".test-layer",key.encode(),stat.S_IFREG|0o400)
    overlay.write("test-source",probe,stat.S_IFREG|0o700)
    overlay.write("test-loop.ko",(tmp/"vsock_loopback.ko").read_bytes(),stat.S_IFREG|0o600)
    overlay.write("test-init",b"""#!/bin/sh
set -eu
(
    while [ ! -d /sys/module/vmw_vsock_virtio_transport ]; do /bin/sleep 0.1; done
    /bin/insmod /test-loop.ko
    exec /test-source
) &
exec /init
""",stat.S_IFREG|0o700)
    new_init=tmp/"source-init.gz"
    new_init.write_bytes((args.image/"initramfs.gz").read_bytes()+overlay.finish())
    v[v.index("-initrd")+1]=new_init
    v[offset]+=" kithrail.layer=1 rdinit=/test-init"
    boot(v,tmp,b"Kithrail x86 source layer passed with private changes",160,args.verbose)

def boot(command,tmp,marker,seconds,verbose=False):
        with subprocess.Popen(command, cwd=tmp, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as process:
            import selectors
            import time
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                deadline = time.monotonic() + seconds
                data = b""
                try:
                    while time.monotonic() < deadline and process.poll() is None:
                        if not data and time.monotonic() >= deadline - seconds + 90:
                            raise RuntimeError("No Linux console output during the first 90 seconds")
                        if not selector.select(0.5):
                            continue
                        chunk=os.read(process.stdout.fileno(),8192)
                        if verbose:print(chunk.decode(errors="replace"),end="",flush=True)
                        data=(data+chunk)[-65536:]
                        if b"Kernel panic" in data:
                            raise RuntimeError("Linux test guest stopped " + data[-2048:].decode(errors="replace"))
                        if b"Kithrail game test failed" in data:
                            raise RuntimeError("Game checks failed "+data[-2048:].decode(errors="replace"))
                        if marker in data:
                            if not verbose:
                                print(marker.decode(),flush=True)
                            return
                finally:
                    process.kill()
            raise RuntimeError(Path(command[0]).name+" guest did not emit expected marker within " + str(seconds) +
                               " seconds. Console tail " + data[-8192:].decode(errors="replace"))

if __name__ == "__main__":
    main()
