"""Run the isolated Linux CPU diagnostic in a disposable ARM64 guest on Apple Silicon.

For translated x86-64 use test_x86_boot.py --model-probe instead.
"""
import argparse
import gzip
import hashlib
import io
import json
import platform
import re
import shutil
import stat
import sys
import tarfile
import tempfile
from pathlib import Path

if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))
from build_guest import Cpio, sha
from package import check_linux_header

BWRAP="bubblewrap-static-0.12.0-r0.apk"
APK_DIGESTS = {
    "x86_64": "e57f0f08f2a7310f5bdbdb9866a8f3dfee45f925c21440114ab2fc1a61bae31e",
    "aarch64": "ca3759aa3ffc1c4ae1d97d31e90ff863bd007bf6c97dd15e83fec8b5636dcd86",
}
WEIGHT_BYTES = 639446688
WEIGHT_SHA256 = "9465e63a22add5354d9bb4b99e90117043c7124007664907259bd16d043bb031"


def bubblewrap(cache, arch):
    apk = (cache/BWRAP).read_bytes()
    if arch not in APK_DIGESTS or sha(apk) != APK_DIGESTS[arch]:
        raise ValueError("Unexpected Alpine v3.23 Bubblewrap package")
    with tarfile.open(fileobj=io.BytesIO(apk), mode="r:gz", ignore_zeros=True) as tar:
        data = tar.extractfile("usr/bin/bwrap.static").read()
    check_linux_header(data, arch, "bwrap.static")
    return data


def copy_weights(weights, disk):
    digest = hashlib.sha256()
    with weights.open("rb") as src, disk.open("wb") as dst:
        while chunk := src.read(1048576):
            if dst.tell() + len(chunk) > WEIGHT_BYTES:
                raise ValueError("Unexpected Qwen3 weight size")
            digest.update(chunk)
            dst.write(chunk)
        if dst.tell() != WEIGHT_BYTES or digest.hexdigest() != WEIGHT_SHA256:
            raise ValueError("Use the pinned Qwen3 0.6B Q8 model for this diagnostic")
        dst.truncate((WEIGHT_BYTES+511)//512*512)


def run(args, command, tmp, disk, boot, *, arch="x86_64", initramfs=None):
    overlay=Cpio()
    def executable(name,path):
        data=path.read_bytes()
        check_linux_header(data, arch, name)
        overlay.write(name,data,stat.S_IFREG|0o755)
    executable("sbin/probe",args.model_probe)
    overlay.write("usr/bin/bwrap",bubblewrap(args.cache, arch),stat.S_IFREG|0o755)
    overlay.write("sbin/tool-suite",Path(__file__).with_name("guest-model-test.sh").read_bytes())
    overlay.write("private-marker",b"must be invisible to the worker")
    content=initramfs if initramfs is not None else (args.image/"initramfs.gz").read_bytes()
    lines=re.findall(rb"\ninsmod /modules/[a-zA-Z0-9_.-]+\.ko",gzip.decompress(content))
    if not lines:raise ValueError("No kernel modules in test guest")
    setup=b""
    if args.benchmark:
        service,worker,weights=args.benchmark
        executable("sbin/kithraild",service)
        executable("sbin/kithrail-model",worker)
        copy_weights(weights,disk)
        setup=f"""echo 'Materializing the local model'
i=0
while [ ! -b /dev/vda ] && [ "$i" -lt 60 ]; do
    sleep 0.05
    i=$((i+1))
done
test -b /dev/vda
head -c {WEIGHT_BYTES} /dev/vda >/work/weights.gguf
chmod 0444 /work/weights.gguf""".encode()
    # Switch to a tmpfs root to exercise a normal Linux host namespace.
    overlay.write("model-init",b"""#!/bin/sh
set -eu
export PATH=/bin:/sbin
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
test "$(uname -m)" = """+arch.encode()+b"""
test "$(ls -1 /sys/class/net)" = lo
echo 'Loading Linux isolation test'
"""+b"".join(lines)+b"""
mount -t tmpfs -o size=1400m tmpfs /work
cd /work
cp -a /bin /usr /sbin /lib /etc /dev /private-marker /probe-init .
mkdir proc sys tmp work
chmod 1777 tmp
mkdir -p work/.home/tmp
chown -R 1000:1000 work
"""+setup+b"""
exec /bin/busybox switch_root /work /probe-init
""",stat.S_IFREG|0o755)
    overlay.write("probe-init",b"""#!/bin/sh
set -eu
export PATH=/bin:/sbin
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev
exec /sbin/probe
""",stat.S_IFREG|0o755)
    check=tmp/"model.gz"
    check.write_bytes(content+overlay.finish())
    trial=command.copy()
    trial[trial.index("-initrd")+1]=check
    console = "ttyAMA0" if arch == "aarch64" else "ttyS0"
    # ARM virt uses MMIO for the private model disk. The x86 microvm keeps its boot option.
    pci = " pci=off" if arch == "x86_64" else ""
    trial[trial.index("-append")+1]=f"console={console} quiet loglevel=4 panic=1 random.trust_cpu=on rdinit=/model-init{pci} ipv6.disable=1"
    if args.benchmark:
        trial[trial.index("-m")+1]="4096"
        trial.extend(["-smp","2"])
    marker=b"Kithrail Linux inference benchmark passed" if args.benchmark else b"Kithrail Bubblewrap isolation passed"
    boot(trial,tmp,marker,5400 if args.benchmark else 120,args.verbose)


def arm64_guest(args, boot):
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise ValueError("ARM64 HVF requires an Apple Silicon Mac")
    qemu = shutil.which("qemu-system-aarch64")
    if not qemu:
        raise ValueError("Install QEMU for aarch64 before running the diagnostic")
    raw = (args.image/"image.json").read_bytes()
    if sha(raw) != args.image_sha256:
        raise ValueError("Unexpected guest manifest digest")
    manifest = json.loads(raw)
    if manifest["version"] != 1 or manifest["arch"] != "aarch64":
        raise ValueError("Expected a Kithrail ARM64 guest image")
    kernel = (args.image/"kernel").read_bytes()
    initramfs = (args.image/"initramfs.gz").read_bytes()
    if sha(kernel) != manifest["kernel_sha256"] or sha(initramfs) != manifest["initrd_sha256"]:
        raise ValueError("Guest image differs from its pinned manifest")
    check_linux_header(kernel, "aarch64", "kernel", kernel=True)
    parent = Path(tempfile.gettempdir()).resolve()
    if parent.is_relative_to(Path(__file__).resolve().parents[1]):
        raise ValueError("Select a private TMPDIR outside the checkout")
    with tempfile.TemporaryDirectory(prefix="kr-armcpu-", dir=parent) as folder:
        tmp = Path(folder)
        (tmp/"kernel").write_bytes(kernel)
        disk = tmp/"model.raw"
        command = [qemu, "-no-user-config", "-machine", "virt,gic-version=3",
                   "-accel", "hvf", "-cpu", "host", "-m", "512", "-no-reboot",
                   "-display", "none", "-nodefaults", "-monitor", "none", "-nic", "none",
                   "-serial", "stdio", "-kernel", "kernel", "-initrd", "", "-append", ""]
        if args.benchmark:
            command.extend(["-drive", "file=model.raw,if=none,format=raw,id=model,readonly=on",
                            "-device", "virtio-blk-device,drive=model"])
        run(args, command, tmp, disk, boot, arch="aarch64", initramfs=initramfs)


def main():
    from test_x86_boot import boot
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arm64-hvf", action="store_true", required=True,
                        help="Boot a networkless ARM64 Linux guest on Apple Silicon")
    parser.add_argument("--image", type=Path, required=True, help="Reviewed build_guest.py image")
    parser.add_argument("--image-sha256", required=True, help="Independently pinned image.json digest")
    parser.add_argument("--cache", type=Path, required=True, help="Directory containing the ARM64 "+BWRAP)
    parser.add_argument("--model-probe", type=Path, required=True,
                        help="Test-only scripts/guest-game-test.rs built for aarch64-unknown-linux-musl")
    parser.add_argument("--benchmark", type=Path, nargs=3, metavar=("DAEMON", "MODEL", "WEIGHTS"),
                        help="Also run a static Linux daemon and CPU model worker with the Qwen3 catalog file")
    parser.add_argument("--verbose", action="store_true", help="Show the disposable Linux console")
    args = parser.parse_args()
    try:
        arm64_guest(args, boot)
    except (OSError, ValueError, KeyError, RuntimeError, tarfile.TarError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
