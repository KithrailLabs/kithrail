"""Read-only Linux desktop smoke test. No host mounts, accounts or network.

The test uses an operator-prepared Debian ext4 image as a source of the
desktop libraries, not as a Kithrail task image. Combine with the normal
test_x86_boot.py kernel and a disposable initramfs overlay.
"""
import gzip
from pathlib import Path
import re
import stat
from build_guest import Cpio


def run(args, command, tmp, disk, boot):
    runner,desktop,daemon,debian=args.desktop
    overlay=Cpio()
    mode=stat.S_IFREG|0o755
    for name,source in [("test-runner",runner),("kithrail-desktop",desktop),("kithraild",daemon)]:
        blob=source.read_bytes()
        if blob[:7]!=b"\x7fELF\x02\x01\x01" or blob[18:20]!=b"\x3e\x00":
            raise ValueError("Expected x86-64 Linux executable for "+name)
        overlay.write("sbin/"+name,blob,mode)
    initrd=(args.image/"initramfs.gz").read_bytes()
    modules=re.findall(rb"^insmod /modules/[a-z0-9_]+\.ko$",gzip.decompress(initrd),re.M)
    if not any(b'ext4.ko' in line for line in modules):
        raise ValueError("Unexpected test appliance")
    init=Path(__file__).with_name("guest-dashboard-init.sh").read_bytes().replace(b"# LOAD_MODULES",b"\n".join(modules))
    if args.without_tray:overlay.write("test-no-indicator",b"1")
    overlay.write("test-init",init,mode)
    overlay.write("sbin/tool-suite",Path(__file__).with_name("guest-dashboard-test.sh").read_bytes(),mode)
    payload=tmp/"desktop.gz"
    payload.write_bytes(initrd+overlay.finish())
    probe=command.copy()
    probe[probe.index("-initrd")+1]=payload
    probe[probe.index("-append")+1]+=" rdinit=/test-init"
    probe[probe.index("-m")+1]="3072"
    probe.extend(["-smp","3","-drive",f"file={debian.resolve(strict=True)},if=none,format=raw,id=desktop,readonly=on",
                  "-device","virtio-blk-device,drive=desktop"])
    boot(probe,tmp,b"Linux desktop connected and left its daemon running",600,args.verbose)
