#!/usr/bin/env python3
"""Pinned graphics, native extension and optional Blender tools, extracted as data only."""
from pathlib import Path, PurePosixPath
from concurrent.futures import ThreadPoolExecutor
import io
import json
import os
import shutil
import tarfile
import zipfile

from devkit import get, require, extract

LOCK = Path(__file__).resolve().parents[1] / "packaging/game-lock.json"
DEBIAN="https://deb.debian.org/debian/"


def fetch(arch, cache, offline, blender=False, *, runtime_only=False):
    info=json.loads(LOCK.read_text())[arch]
    require(not blender or arch=="x86_64","The pinned Blender bundle is for Linux x86-64")
    jobs=[]
    for d in info["packages"]:
        # Rendering uses the runtime libraries. Do not download development
        # headers, native compiler tools or the Rust distribution for it.
        if runtime_only and d["package"].endswith(("-dev", "-x86-64-linux-gnu")):
            continue
        jobs.append((d["package"], DEBIAN+d["file"], d["sha256"], d["bytes"]))
    rust={} if runtime_only else info.get("rust",{})
    for key, entry in [("godot",info["godot"]), *rust.items()]:
        jobs.append((key,entry["url"],entry["sha256"],entry.get("bytes",192*1024*1024)))
    if blender:
        b=info["blender"]
        jobs.append(("blender",b["url"],b["sha256"],600*1024*1024))
    def one(job):
        name,url,digest,size=job
        return name,get(cache/arch,url,digest,size,offline)
    with ThreadPoolExecutor(max_workers=4) as pool:
        return dict(pool.map(one,jobs))

def deb_data(path):
    """Read only the data archive. Never run a maintainer script."""
    with path.open("rb") as stream:
        require(stream.read(8)==b"!<arch>\n","Expected Debian archive")
        while header:=stream.read(60):
            require(len(header)==60 and header[58:]==b"\x60\n","Malformed ar header")
            name=header[:16].strip().rstrip(b"/")
            length=int(header[48:58])
            require(0<=length<=path.stat().st_size,"Invalid ar member size")
            if name in (b"data.tar.xz",b"data.tar.gz",b"data.tar.zst"):
                payload=stream.read(length)
                require(len(payload)==length,"Truncated Debian package")
                return tarfile.open(fileobj=io.BytesIO(payload),mode="r|*")
            stream.seek(length+(length%2),1)
    raise ValueError("Missing data archive")


def debian(root,arch,packages,*,runtime_only=False):
    triple=arch+"-linux-gnu"
    lib="usr/lib/"+triple+"/"
    prefix=root/"gnu"
    deferred={}
    for key,path in packages.items():
        if path.suffix!=".deb":
            continue
        with deb_data(path) as tar:
            for member in tar:
                if member.isdir():
                    continue
                rel=member.name.removeprefix("./")
                if rel.startswith("usr/share/doc/") and rel.endswith("/copyright") and member.isfile():
                    extract(root,tar,member,"share/licenses/debian/"+key)
                    continue
                if runtime_only and not (
                        (rel.startswith(lib) and ".so" in PurePosixPath(rel).name)
                        or rel.startswith(("usr/share/glvnd/egl_vendor.d/", "usr/share/fonts/truetype/dejavu/"))
                        or rel in ("usr/bin/jq", "usr/bin/sha256sum", "usr/bin/cp")):
                    continue
                if key == "libssl-dev":
                    # A single, ABI-matched prefix also works with the static
                    # musl toolchain. Keep it off the system loader's path.
                    if rel in (lib+"libcrypto.a", lib+"libssl.a"):
                        extract(root,tar,member,"openssl/lib/"+rel[len(lib):])
                    elif rel.endswith(".h") and rel.startswith((
                            "usr/include/openssl/", "usr/include/"+triple+"/openssl/")):
                        header=rel.removeprefix("usr/include/").removeprefix(triple+"/")
                        extract(root,tar,member,"openssl/include/"+header)
                    continue
                # Linux ships case-colliding netfilter headers. Neither
                # development guests nor these graphics tools require them.
                if rel.startswith("usr/include/linux/netfilter"):
                    continue
                if rel.startswith(lib):
                    leaf=rel.removeprefix(lib)
                    if "/" in leaf and not leaf.startswith(("dri/swrast_dri","dri/libdril_dri","binutils/","bfd-plugins/","ldscripts/")):
                        continue
                elif rel.startswith(("usr/include/","usr/lib/gcc/","usr/libexec/gcc/","usr/share/glvnd/egl_vendor.d/",
                                     "usr/share/fonts/truetype/dejavu/")):
                    pass
                elif rel in ("usr/bin/jq","usr/bin/sha256sum","usr/bin/cp"):
                    # The game checks query the real export manifest with jq.
                    # Staging and hash verification use GNU command options.
                    pass
                elif rel.startswith("usr/bin/"+triple+"-"):
                    if rel.split(triple+"-",1)[1] not in ("gcc-14","cpp-14","ld.bfd","ld","as","ar","nm","ranlib","objcopy","objdump","readelf","strip"):
                        continue
                else:
                    continue
                if member.issym():
                    dest=prefix/rel
                    target=member.linkname
                    if target.startswith("/lib/"):
                        source=prefix/"usr"/target[1:]
                    elif target.startswith("/"):
                        source=prefix/target[1:]
                    else:
                        source=dest.parent/target
                    require(source.resolve().is_relative_to(prefix) and dest.resolve().is_relative_to(prefix),"External library link")
                    deferred[dest]=source
                    continue
                if member.isfile():
                    extract(root,tar,member,"gnu/"+rel)
    for _ in range(4):
        for dest,source in deferred.items():
            if not os.path.lexists(dest) and source.is_file():
                dest.parent.mkdir(parents=True,exist_ok=True)
                dest.symlink_to(os.path.relpath(source,dest.parent))
    for name in ["libc.so.6","libGL.so.1","libX11.so.6","libEGL.so.1","libstdc++.so.6","dri/swrast_dri.so"]:
        require((prefix/lib/name).is_file(),"Missing game runtime library "+name)
    for command in ["jq","sha256sum","cp"]:
        exe=prefix/"usr/bin"/command
        require(exe.is_file(),"Missing export utility "+str(exe))
        (root/"bin"/command).symlink_to(os.path.relpath(exe,root/"bin"))
    if arch=="x86_64" and not runtime_only:
        for name,command in [("gcc","gcc-14"),("cc","gcc-14"),("cpp","cpp-14"),("ld","ld.bfd"),
                             *[(x,x) for x in ["as","ar","nm","ranlib","objcopy","objdump","readelf","strip"]]]:
            exe=prefix/"usr/bin"/(triple+"-"+command)
            require(exe.is_file(),"GNU utility missing "+str(exe))
            (root/"bin"/name).symlink_to(os.path.relpath(exe,root/"bin"))
    fonts=prefix/"fonts.conf"
    fonts.write_text("""<?xml version="1.0"?>
<fontconfig>
  <dir>/opt/tools/gnu/usr/share/fonts/truetype/dejavu</dir>
  <cachedir>/work/.home/fontcache</cachedir>
  <alias><family>sans-serif</family><prefer><family>DejaVu Sans</family></prefer></alias>
</fontconfig>
""")


def install_godot(root,path,arch):
    name="Godot_v4.7.2-stable_linux."+("arm64" if arch=="aarch64" else arch)
    dest=root/"bin/godot"
    with zipfile.ZipFile(path) as zip_file:
        require(zip_file.getinfo(name).file_size<=400*1024*1024,"Godot binary too large")
        with zip_file.open(name) as src,dest.open("xb") as out:
            shutil.copyfileobj(src,out)
    dest.chmod(0o755)


def install_blender(root,path):
    folder="blender-5.1.2-linux-x64/"
    with tarfile.open(path,mode="r|xz") as tar:
        for member in tar:
            if member.isdir():continue
            require(member.name.startswith(folder),"Unexpected Blender archive")
            relative=member.name.removeprefix(folder)
            if relative=="blender" or relative.startswith(("5.1/","lib/","license/")) or relative.endswith(".txt"):
                extract(root,tar,member,"blender/"+relative)
    require((root/"blender/blender").is_file(),"Missing Blender")
    (root/"bin/blender").symlink_to("../blender/blender")


def install(args, *, runtime_only=False):
    packages=fetch(args.arch,args.cache/"graphics",args.offline,args.blender,runtime_only=runtime_only)
    debian(args.root,args.arch,packages,runtime_only=runtime_only)
    install_godot(args.root,packages["godot"],args.arch)
    tools={"godot":"4.7.2-standard","glibc":"2.41","jq":"1.7.1","sha256sum":"9.7","cp":"9.7"}
    if args.blender:
        install_blender(args.root,packages["blender"])
        tools["blender"]="5.1.2"
    (args.root/"share/game-lock.json").write_bytes(LOCK.read_bytes())
    return tools
