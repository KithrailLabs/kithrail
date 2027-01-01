"""Build three trusted Linux test peers on a QEMU-only Ethernet switch.

Only the test runner imports this module. The boot archive has no task
agent, model worker, project inputs, host volumes, forwarding or uplink.
"""
import json
import os
import platform
from pathlib import Path
import shutil
import socket
import stat
import struct
import subprocess
import tarfile
import time
import zlib

from build_guest import Cpio, SUMS, VERSION, sha
from lan_switch import mac
from verify_peer_os import Linux, check

EXECUTABLE = stat.S_IFREG | 0o755
ARCH = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64"}.get(platform.machine())


def trusted_elf(path, arch):
    blob = path.read_bytes()
    machine = {"aarch64": 183, "x86_64": 62}[arch]
    check(blob[:6] == b"\x7fELF\x02\x01" and int.from_bytes(blob[18:20], "little") == machine,
          f"Expected a Linux {arch} executable")
    return blob


def drivers(tmp, modules, archive):
    """Load only dependencies of the transport, console and network drivers."""
    seven = shutil.which("7zz") or shutil.which("7z")
    check(seven, "Install 7-Zip to extract the pinned kernel drivers")
    (tmp / "drivers.sqfs").write_bytes(modules)
    subprocess.run([seven, "x", "-y", "-odrivers", "drivers.sqfs", "modules/*/modules.dep",
                    "modules/*/kernel/*", "-r"], cwd=tmp, check=True, stdout=subprocess.DEVNULL)
    deps = next((tmp / "drivers/modules").glob("*/modules.dep"))
    graph = {name: rest.split() for name, rest in
             (row.split(":", 1) for row in deps.read_text().splitlines())}
    commands = []

    def add(name):
        path = "drivers/" + Path(name).name
        if path in archive.names:
            return
        for requirement in graph[name]:
            add(requirement)
        archive.write(path, (deps.parent / name).read_bytes())
        commands.append("insmod /" + path)

    for module in graph:
        if Path(module).stem in ("virtio_mmio", "virtio_console", "virtio_net"):
            add(module)
    return "\n".join(commands)


def assemble(work, cache, daemon, bridge, arch):
    check(arch in SUMS, "Expected ARM64 or x86-64")
    tmp = work / arch
    tmp.mkdir(mode=0o700)
    iso = cache / f"alpine-virt-{VERSION}-{arch}.iso"
    root = cache / f"alpine-minirootfs-{VERSION}-{arch}.tar.gz"
    for path, digest in zip((iso, root), SUMS[arch]):
        check(sha(path.read_bytes()) == digest, "Invalid pinned Alpine archive")

    def boot(name):
        return subprocess.check_output([shutil.which("bsdtar") or "tar", "-xOf", iso, "boot/" + name])

    kernel = boot("vmlinuz-virt")
    if arch == "aarch64":
        check(kernel[4:8] == b"zimg", "Expected ARM zboot")
        offset, size = struct.unpack_from("<II", kernel, 8)
        kernel = zlib.decompress(kernel[offset:offset + size], 31)
        check(kernel[56:60] == b"ARMd", "Invalid ARM kernel")
    (tmp / "vmlinuz").write_bytes(kernel)

    archive = Cpio()
    for directory in ("bin", "dev", "drivers", "etc", "lib", "proc", "sbin", "sys", "tmp"):
        archive.write(directory, mode=stat.S_IFDIR | 0o755)
    archive.write("dev/console", mode=stat.S_IFCHR | 0o600, device=(5, 1))
    archive.write("dev/null", mode=stat.S_IFCHR | 0o666, device=(1, 3))
    with tarfile.open(root) as release:
        for member in release:
            name = member.name.removeprefix("./")
            if name in ("bin/busybox", f"lib/ld-musl-{arch}.so.1") and member.isfile():
                archive.write(name, release.extractfile(member).read(), EXECUTABLE)
    for alias in "sh cat insmod ip ls mount poweroff sed sleep".split():
        archive.write("bin/" + alias, b"busybox", stat.S_IFLNK | 0o777)
    archive.write("etc/passwd", b"root:x:0:0:root:/root:/bin/sh\npeer:x:1000:1000:peer:/tmp:/bin/sh\n")
    archive.write("etc/group", b"root:x:0:\npeer:x:1000:\n")
    archive.write(".lan-rehearsal")
    archive.write("sbin/kithraild", trusted_elf(daemon, arch), EXECUTABLE)
    archive.write("sbin/lan-peer", trusted_elf(bridge, arch), EXECUTABLE)
    setup = Path(__file__).with_name("lan-peer-init.sh").read_text()
    modules = drivers(tmp, boot("modloop-virt"), archive)
    archive.write("init", setup.replace("# LOAD_DRIVERS", modules).encode(), EXECUTABLE)
    (tmp / "boot.gz").write_bytes(archive.finish())


def guest_args(index, arch, *, external_switch=False):
    """Select the private frame switch or an in-QEMU hub for carrier tests."""
    check(index in (0, 1, 2), "Invalid test index")
    mixed = ARCH == "aarch64" and arch == "x86_64" and index == 2
    check(ARCH in SUMS and (arch == ARCH or mixed), "Unexpected test machine")
    qemu = shutil.which("qemu-system-" + arch)
    check(qemu, "Install QEMU for the host architecture")
    accel = "hvf" if platform.system() == "Darwin" else "kvm"
    if arch == "aarch64":
        machine, console = "virt,gic-version=3", "ttyAMA0"
    elif mixed:
        # A translated microvm can stall before the kernel has calibrated
        # its first timer. Q35 provides an independent clock reference. Use
        # PCI variants of the same three devices, still without an uplink.
        machine, console = "q35", "ttyS0"
    else:
        machine, console = "microvm,acpi=on,auto-kernel-cmdline=on", "ttyS0"
    bus_type = "pci" if mixed else "device"
    args = [qemu, "-no-user-config", "-machine", machine, "-accel", "tcg" if mixed else accel,
            "-cpu", "max" if mixed else "host", "-smp", "1" if mixed else "2",
            "-m", "512", "-no-reboot", "-display", "none", "-nodefaults", "-monitor", "none",
            "-serial", f"file:console{index}.log",
            "-kernel", arch + "/vmlinuz", "-initrd", arch + "/boot.gz", "-append",
            f"console={console} panic=1 loglevel=3 peer={index + 21} epoch={int(time.time())}",
            "-chardev", "stdio,id=control,signal=off", "-device", f"virtio-serial-{bus_type}",
            "-device", "virtserialport,chardev=control,name=lab-control,nr=1",
            "-device", f"virtio-rng-{bus_type}"]
    if external_switch:
        return args + ["-netdev", f"stream,id=wire,server=off,addr.type=unix,addr.path=link{index}",
                       "-device", f"virtio-net-{bus_type},netdev=wire,id=ethernet,mac={mac(index)}"]
    args += ["-qmp", f"unix:monitor{index},server=on,wait=off"]
    for i in ((1, 2) if index == 0 else (index,)):
        server = "on" if index == 0 else "off"
        args += ["-netdev", f"stream,id=wire{i},server={server},addr.type=unix,addr.path=link{i}"]
        if index == 0:
            args += ["-netdev", f"hubport,id=h{i},hubid=0,netdev=wire{i}"]
    bus = "hub" if index == 0 else f"wire{index}"
    if index == 0:
        args += ["-netdev", "hubport,id=hub,hubid=0"]
    args += ["-device", f"virtio-net-{bus_type},netdev={bus},id=ethernet,mac={mac(index)}"]
    return args


class Peer(Linux):
    def __init__(self, tmp, index, arch, switch):
        self.index = index
        self.switch = switch
        self.link_retries = 0
        self.monitor = tmp / f"monitor{index}"
        check(len(os.fsencode(self.monitor)) < 104, "Choose a shorter private temporary path")
        proc = subprocess.Popen(guest_args(index, arch, external_switch=switch is not None), cwd=tmp,
                                env={"HOME": str(tmp), "PATH": "/usr/bin:/bin"},
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        super().__init__(proc, None, 0)
        try:
            check(self.receive(b"R") == b"ready", "Missing Linux ready signal")
            self.device = self.rpc("identity")
        except BaseException:
            self.close()
            raise

    def restart(self):
        self.send(b"B")
        check(self.receive(b"R") == b"restarted" and self.rpc("identity") == self.device,
              "Test daemon did not recover its original identity")

    def shutdown(self):
        self.send(b"Q")
        check(self.proc.wait(timeout=12) == 0, "Test peer failed to power down")

    def counters(self):
        self.send(b"D")
        return json.loads(self.receive(b"D"))

    def link(self, enabled):
        """Disconnect an interface without stopping the guest or the other two peers."""
        if self.switch is not None:
            check(self.counters()["carrier"] == 1, "Lost carrier during packet loss test")
            self.switch.link(self.index, enabled)
            return
        expected = int(enabled)
        check(self.counters()["carrier"] != expected, "Unexpected initial carrier state")
        start = time.monotonic()
        self._set_link(enabled)
        # A monitor acknowledgement only confirms a change to the emulated
        # device. Occasionally Linux misses the virtio configuration interrupt.
        # Reassert the transition before counting it, within the same deadline.
        retry = iter((.4, 1.4))
        next_retry = next(retry)
        while True:
            carrier = self.counters()["carrier"]
            elapsed = time.monotonic() - start
            check(elapsed < 3, "Guest did not observe the virtual link change")
            if carrier == expected:
                return
            if elapsed >= next_retry:
                self.link_retries += 1
                self._set_link(not enabled)
                time.sleep(.05)
                self._set_link(enabled)
                next_retry = next(retry, 3.)
            time.sleep(.025)

    def _set_link(self, enabled):
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(5)
            sock.connect(str(self.monitor))
            with sock.makefile("rb") as reader:
                check("QMP" in json.loads(reader.readline(65536)), "Missing monitor greeting")
                for cmd in ({"execute": "qmp_capabilities"},
                            {"execute": "set_link", "arguments": {"name": "ethernet", "up": enabled}}):
                    sock.sendall(json.dumps(cmd).encode() + b"\r\n")
                    while True:
                        result = json.loads(reader.readline(65536))
                        if "event" not in result:
                            check("return" in result, "Virtual interface change failed")
                            break
