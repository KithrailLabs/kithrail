"""Run unprivileged Linux sandbox checks in a separate x86 TCG instance."""
import gzip
import re
import shutil
import stat
import tarfile
from pathlib import Path
from build_guest import Cpio, sha

BWRAP="bubblewrap-static-0.12.0-r0.apk"
DIGEST="e57f0f08f2a7310f5bdbdb9866a8f3dfee45f925c21440114ab2fc1a61bae31e"


def run(args, command, tmp, disk, boot):
    package=args.cache/BWRAP
    if sha(package.read_bytes())!=DIGEST:
        raise ValueError("Unexpected Alpine v3.23 Bubblewrap package")
    overlay=Cpio()
    def executable(name,path):
        data=path.read_bytes()
        if data[:4]!=b"\x7fELF" or data[18:20]!=b"\x3e\x00":
            raise ValueError("Expected a Linux x86-64 executable")
        overlay.write(name,data,stat.S_IFREG|0o755)
    executable("sbin/probe",args.model_probe)
    with tarfile.open(package) as tar:
        overlay.write("usr/bin/bwrap",tar.extractfile("usr/bin/bwrap.static").read(),stat.S_IFREG|0o755)
    overlay.write("sbin/tool-suite",Path(__file__).with_name("guest-model-test.sh").read_bytes())
    overlay.write("private-marker",b"must be invisible to the worker")
    content=(args.image/"initramfs.gz").read_bytes()
    lines=re.findall(rb"\ninsmod /modules/[a-zA-Z0-9_.-]+\.ko",gzip.decompress(content))
    if not lines:raise ValueError("No kernel modules in test guest")
    setup=b""
    if args.benchmark:
        service,worker,weights=args.benchmark
        executable("sbin/kithraild",service)
        executable("sbin/kithrail-model",worker)
        length=weights.stat().st_size
        if length!=639446688:
            raise ValueError("Use the bundled, pinned Qwen3 0.6B Q8 model for this diagnostic")
        with weights.open("rb") as src,disk.open("wb") as dst:
            shutil.copyfileobj(src,dst,1048576)
            dst.truncate((length+511)//512*512)
        setup=f"""echo 'Materializing the local model'
head -c {length} /dev/vda >/work/weights.gguf
chmod 0444 /work/weights.gguf""".encode()
    # Switch to a tmpfs root to exercise a normal Linux host namespace.
    overlay.write("model-init",b"""#!/bin/sh
set -eu
export PATH=/bin:/sbin
mount -t devtmpfs devtmpfs /dev
mount -t proc proc /proc
mount -t sysfs sysfs /sys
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
    trial[trial.index("-append")+1]="console=ttyS0 quiet loglevel=4 panic=1 random.trust_cpu=on rdinit=/model-init pci=off ipv6.disable=1"
    if args.benchmark:
        trial[trial.index("-m")+1]="4096"
        trial.extend(["-smp","2"])
    marker=b"Kithrail Linux inference benchmark passed" if args.benchmark else b"Kithrail Bubblewrap isolation passed"
    boot(trial,tmp,marker,5400 if args.benchmark else 120,args.verbose)
