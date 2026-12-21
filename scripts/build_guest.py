#!/usr/bin/env python3
"""Assemble a pinned, networkless Linux appliance. No root privileges or mounts."""
import argparse
import gzip
import hashlib
import io
import json
import os
import pathlib
import platform
import re
import shutil
import stat
import struct
import subprocess
import tarfile
import tempfile
import urllib.request
import zlib

VERSION = "3.23.8"
SUMS = {
    "aarch64": ("a7a629b626a7bb9e72590b5ff37261aea99cf3fa5ddd395ca4681f15465a6f94",
                "3f1bd6811370264cc363bb991ff15ac67621b239ea6e25ff2eb22af3d0641473"),
    "x86_64": ("5e0879304cfbc433bcafd007f5ef88f6c717020bf739a7636b5d5598fd1b4671",
               "56e2810205c17a5dff78cdd7b2c2af4ccdef16f18d765d5bb0f527438b136676"),
}
HERE = pathlib.Path(__file__).resolve().parent
def sha(data):
    return hashlib.sha256(data).hexdigest()

def verified(dest, arch, name, expected):
    path = dest / name
    if not path.exists():
        with urllib.request.urlopen(f"https://dl-cdn.alpinelinux.org/alpine/v3.23/releases/{arch}/{name}",timeout=120) as reader:
            data = reader.read(128 * 1024 * 1024)
        if sha(data) != expected:
            raise ValueError(f"download checksum mismatch on {name}")
        path.write_bytes(data)
    if sha(path.read_bytes()) != expected:
        raise ValueError(f"unexpected checksum on {path}")
    return path

class Cpio:
    """Minimal newc writer with normalized timestamps, permissions and ownership."""
    def __init__(self):
        self.buf = io.BytesIO()
        self.names = set()
    def write(self,name,data=b"",mode=stat.S_IFREG|0o644,device=(0,0)):
        if name in self.names:
            raise ValueError(f"duplicate entry {name}")
        self.names.add(name)
        path = name.encode()+b"\0"
        hdr = [len(self.names),mode,0,0,1,0,len(data),0,0,*device,len(path),0]
        self.buf.write(b"070701"+b"".join(("%08x"%n).encode() for n in hdr)+path)
        self.buf.write(bytes(-self.buf.tell()%4))
        self.buf.write(data)
        self.buf.write(bytes(-self.buf.tell()%4))
    def finish(self):
        self.write("TRAILER!!!",mode=0)
        self.buf.write(bytes(-self.buf.tell()%512))
        return gzip.compress(self.buf.getvalue(),compresslevel=5,mtime=0)

def build(args, scratch):
    arch = args.arch
    cache=args.cache or scratch
    cache.mkdir(exist_ok=True,parents=True)
    output = args.output
    output.mkdir(exist_ok=True,parents=True)
    if args.offline:
        for name in (f"alpine-virt-{VERSION}-{arch}.iso",f"alpine-minirootfs-{VERSION}-{arch}.tar.gz"):
            if not (cache/name).is_file():
                raise ValueError(f"Missing offline archive: {name}")
    iso = verified(cache,arch,f"alpine-virt-{VERSION}-{arch}.iso", SUMS[arch][0])
    root = verified(cache,arch,f"alpine-minirootfs-{VERSION}-{arch}.tar.gz", SUMS[arch][1])
    bsdtar = shutil.which("bsdtar") or "tar"
    seven = shutil.which("7zz") or "7z"
    def iso_file(name):
        return subprocess.check_output([bsdtar,"-xOf",str(iso),"boot/"+name])
    kernel = iso_file("vmlinuz-virt")
    if arch == "aarch64":
        if kernel[4:8]!=b"zimg":
            raise ValueError("expected ARM zboot")
        off,n=struct.unpack_from("<II",kernel,8)
        kernel=zlib.decompress(kernel[off:off+n],31)
        if kernel[56:60]!=b"ARMd":
            raise ValueError("invalid Linux Image")
    else:
        # Firecracker needs the ELF image, not a BIOS boot sector.
        image=None
        for magic in (b"\x1f\x8b\x08",b"\x28\xb5\x2f\xfd",b"\xfd7zXZ\x00"):
            pos=kernel.find(magic)
            while pos>=0:
                try:
                    if magic[0]==31:
                        candidate=zlib.decompress(kernel[pos:],31)
                    elif magic[0]==253:
                        import lzma
                        candidate=lzma.LZMADecompressor().decompress(kernel[pos:])
                    else:
                        candidate=subprocess.run(["zstd","-dc"],input=kernel[pos:],capture_output=True).stdout
                    if candidate.startswith(b"\x7fELF"):
                        image=candidate
                        break
                except (OSError,EOFError,ValueError,zlib.error):
                    pass
                pos=kernel.find(magic,pos+1)
            if image:
                break
        if not image:
            raise ValueError("cannot extract Linux ELF kernel")
        kernel=image
    (scratch/"mods.sqfs").write_bytes(iso_file("modloop-virt"))
    subprocess.run([seven,"x","-y","-omods","mods.sqfs","modules/*/modules.dep","modules/*/kernel/*","-r"],cwd=scratch,check=True,stdout=subprocess.DEVNULL)
    deps=next((scratch/"mods/modules").glob("*/modules.dep"))
    graph={}
    for line in deps.read_text().splitlines():
        name,rest=line.split(":",1)
        graph[name]=rest.split()
    modules=[]
    def add(path):
        if path in modules:return
        for d in graph[path]:add(d)
        modules.append(path)
    for mod in ("virtio_mmio","virtio_blk","ext4","vmw_vsock_virtio_transport","overlay","fuse"):
        for path in graph:
            if path.endswith("/"+mod+".ko"):
                add(path)
    elf = args.binary.read_bytes()
    if elf[:4]!=b"\x7fELF" or struct.unpack_from("<H",elf,18)[0]!={"aarch64":183,"x86_64":62}[arch]:
        raise ValueError("guest binary architecture mismatch")
    c=Cpio()
    for folder in ("bin","dev","etc","lib","modules","opt","opt/tools","proc","run","sbin","sys","tmp","usr","usr/bin","usr/lib","work"):
        c.write(folder,mode=stat.S_IFDIR|0o755)
    c.write("dev/console",mode=stat.S_IFCHR|0o600,device=(5,1))
    c.write("dev/null",mode=stat.S_IFCHR|0o666,device=(1,3))
    with tarfile.open(root) as tar:
        for member in tar:
            path=member.name.removeprefix("./")
            if path in ("bin/busybox",f"lib/ld-musl-{arch}.so.1") and member.isfile():
                c.write(path,tar.extractfile(member).read(),stat.S_IFREG|0o755)
    for name in "sh ash test [ [[ awk basename dirname cat chmod chown clear cmp cp cut date df diff du echo env false find grep head id insmod ln ls mkdir mount mv od printf pwd readlink rm sed sha256sum sleep sort stat tail tar touch tr true uname wc whoami xargs which realpath rmdir tee uniq mktemp seq timeout kill ps nproc".split():
        c.write("bin/"+name,b"busybox",stat.S_IFLNK|0o777)
    # The signed Alpine release image also contains the ext4 formatter. Run it
    # on the new private block device before exposing the unprivileged worker.
    # This keeps filesystem tools out of the host's trusted launch path.
    package = re.compile(rf"apks/{arch}/(e2fsprogs(-libs)?|libblkid|libcom_err|libuuid|libeconf)-[0-9].*\.apk")
    library = re.compile(r"usr/lib/lib(e2p|ext2fs|blkid|com_err|uuid|econf)\.so\.[0-9.]+")
    for name in subprocess.check_output([bsdtar,"-tf",str(iso)],text=True).splitlines():
        if not package.fullmatch(name):
            continue
        blob = subprocess.check_output([bsdtar,"-xOf",str(iso),name])
        with tarfile.open(fileobj=io.BytesIO(gzip.decompress(blob)),mode="r:",ignore_zeros=True) as apk:
            for entry in apk:
                if entry.name not in ("etc/mke2fs.conf","sbin/mke2fs") and not library.fullmatch(entry.name):
                    continue
                if entry.issym() and library.fullmatch("usr/lib/"+entry.linkname):
                    c.write(entry.name,entry.linkname.encode(),stat.S_IFLNK|0o777)
                elif entry.isfile():
                    c.write(entry.name,apk.extractfile(entry).read(),stat.S_IFREG|(0o700 if entry.name=="sbin/mke2fs" else 0o644))
    if "sbin/mke2fs" not in c.names:
        raise ValueError("missing guest ext4 formatter")
    commands=[]
    for mod in modules:
        name="modules/"+pathlib.Path(mod).name
        data=(deps.parent/mod).read_bytes()
        c.write(name,data)
        commands.append("insmod /"+name)
    init=(HERE/"guest-init.sh").read_text().replace("# LOAD_MODULES","\n".join(commands)).encode()
    c.write("init",init,stat.S_IFREG|0o755)
    c.write(".kithrail-guest")
    c.write("sbin/kithrail-guest",elf,stat.S_IFREG|0o755)
    c.write("etc/passwd",b"root:x:0:0:root:/root:/bin/sh\nworker:x:1000:1000:worker:/work/.home:/bin/sh\n")
    c.write("etc/group",b"root:x:0:\nworker:x:1000:\n")
    c.write("lib/libc.musl-"+arch+".so.1",("ld-musl-"+arch+".so.1").encode(),stat.S_IFLNK|0o777)
    initrd=c.finish()
    (output/"kernel").write_bytes(kernel)
    (output/"initramfs.gz").write_bytes(initrd)
    manifest={"version":1,"arch":arch,"source_layer":1,"protected_inputs":1,"display_cue":1,"kernel_sha256":sha(kernel),"initrd_sha256":sha(initrd),"tools_sha256":None}
    (output/"image.json").write_text(json.dumps(manifest,indent=2)+"\n")
    print(json.dumps(manifest))
def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch",choices=list(SUMS),default="aarch64" if platform.machine() in ("arm64","aarch64") else "x86_64")
    parser.add_argument("--offline",action="store_true")
    parser.add_argument("--binary",required=True,type=pathlib.Path)
    parser.add_argument("--output",required=True,type=pathlib.Path)
    parser.add_argument("--cache",type=pathlib.Path)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="kithrail-image-") as scratch:
        build(args,pathlib.Path(scratch))
if __name__=="__main__":
    main()
