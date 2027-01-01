#!/usr/bin/env python3
"""Assemble a transferable Linux x86-64 CPU package from trusted static
workers and an optional dynamically linked desktop. Does not execute foreign programs or install host services.

This uses the same kernel, image builder, developer layers, signed model catalog,
service definitions and notices as the native packager. Supply the matching
native kithraild as the catalog verifier on the build computer.
"""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import stat
import shutil
import struct
import tarfile
import tempfile
import gzip
from devkit import layer_options, resolve_layer_options
import rust_notices
from package import ROOT, VERSION, add_guest, add_model, cached_tools_option, copy, frontend_packages, linux_kit, lookup_notices, notices, sha

ARCH="x86_64"
KIT_NAME=f"kithrail-{VERSION}-linux-x86_64.tar.gz"


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def validate_executable(path, *, desktop=False):
    """Workers are static. Only a desktop can use the x86-64 glibc interpreter."""
    md=path.lstat()
    require(stat.S_ISREG(md.st_mode) and md.st_mode & 0o111 and not md.st_mode & 0o6000,
            f"Expected a regular unprivileged executable at {path}")
    with path.open("rb") as fh:
        header=fh.read(64)
        require(header[:7]==b"\x7fELF\x02\x01\x01" and len(header)==64, f"Expected a 64-bit little-endian ELF at {path}")
        kind,machine=struct.unpack_from("<HH",header,16)
        entry,phoff=struct.unpack_from("<QQ",header,24)
        size,count=struct.unpack_from("<HH",header,54)
        require(kind in (2,3) and machine==62 and entry and size==56 and 0<count<256 and phoff+size*count<=md.st_size,
                f"Expected x86-64 Linux output at {path}")
        executable=False
        interpreter=False
        dependencies=False
        for n in range(count):
            fh.seek(phoff+size*n)
            ty,flags,offset,vaddr,_,length,*_=struct.unpack("<IIQQQQQQ",fh.read(size))
            require(offset+length<=md.st_size,f"Invalid segment in {path}")
            if ty==3:
                require(desktop and not interpreter and length<=256,f"Unexpected interpreter in {path}")
                fh.seek(offset)
                require(fh.read(length)==b"/lib64/ld-linux-x86-64.so.2\0",f"Unexpected Linux loader at {path}")
                interpreter=True
            if ty==1 and flags&1 and vaddr<=entry<vaddr+length:
                executable=True
            if ty==2:
                require(length%16==0 and length<=1048576,"Unexpected dynamic table")
                fh.seek(offset)
                for tag,_ in struct.iter_unpack("<qQ",fh.read(length)):
                    if tag==0: break
                    if tag==1:
                        require(desktop,f"Shared dependency in {path}")
                        dependencies=True
                    require(tag not in (15,29),f"Unexpected library search path in {path}")
        require(executable, f"No entry point in {path}")
        require(desktop==(interpreter and dependencies),f"Missing dynamic desktop runtime in {path}")


def archive(folder, out):
    # No account homes, local settings, host paths, symlinks or device files
    # are copied. Unpack as an ordinary user to a fresh installation prefix.
    inputs=sorted(p for p in folder.rglob("*") if not p.is_dir() or p.is_symlink())
    manifest={}
    ceiling=sum(p.lstat().st_size+2048 for p in inputs)
    require(shutil.disk_usage(out.parent).free>=ceiling*102//100+2*1024**3,
            "Insufficient space for a worker archive plus the 2 GiB reserve")
    with out.open("xb") as raw:
        try:
            with gzip.GzipFile(filename="",mode="wb",compresslevel=2,mtime=0,fileobj=raw) as compressed:
                with tarfile.open(mode="w|",fileobj=compressed) as tar:
                    for path in inputs:
                        rel=path.relative_to(folder).as_posix()
                        require(path.is_file() and not path.is_symlink(), f"Unexpected input {rel}")
                        require("\n" not in rel and "\\" not in rel, "Unexpected file name")
                        info=tarfile.TarInfo("kithrail/"+rel)
                        info.size=path.stat().st_size
                        info.mode=0o755 if path.stat().st_mode & 0o111 else 0o644
                        manifest[rel]=sha(path)
                        with path.open("rb") as f:
                            tar.addfile(info,f)
                    data="".join(f"{s}  {p}\n" for p,s in manifest.items()).encode()
                    info=tarfile.TarInfo("kithrail/SHA256SUMS")
                    info.size=len(data)
                    tar.addfile(info,io.BytesIO(data))
        except BaseException:
            out.unlink(missing_ok=True)
            raise
    return manifest


def verify_archive(out, manifest):
    pending=dict(manifest)
    with tarfile.open(out,mode="r|gz") as tar:
        sums=False
        for item in tar:
            require(item.isfile() and item.name.startswith("kithrail/"), "Unexpected payload")
            rel=item.name[8:]
            with tar.extractfile(item) as file:
                if rel=="SHA256SUMS":
                    require(not sums and file.read()=="".join(f"{s}  {p}\n" for p,s in manifest.items()).encode(),"Invalid manifest")
                    sums=True
                else:
                    expected=pending.pop(rel)
                    require(hashlib.file_digest(file,"sha256").hexdigest()==expected,f"Changed {rel}")
    require(sums and not pending,"Incomplete transfer kit")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binaries",type=Path,required=True,help="Static Linux builds of kithraild, kithrail-vm and kithrail-guest")
    parser.add_argument("--model-worker",type=Path,required=True,help="Static Linux CPU build of kithrail-model")
    parser.add_argument("--desktop",type=Path,help="Optional x86-64 glibc Tauri desktop binary. The worker still supports headless operation.")
    parser.add_argument("--native-bin",type=Path,required=True,help="Directory with the corresponding native kithraild for catalog verification")
    parser.add_argument("--cache",type=Path,required=True)
    parser.add_argument("--output",type=Path,required=True,help="New .tar.gz file outside the source tree")
    parser.add_argument("--offline",action="store_true")
    parser.add_argument("--stock-inference",action="store_true",help="The supplied worker uses the unmodified upstream token lookup")
    parser.add_argument("--minimal-image",action="store_true")
    layer_options(parser)
    rust_notices.options(parser)
    cached_tools_option(parser)
    group=parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--weights",type=Path)
    group.add_argument("--team-weights",type=Path)
    group.add_argument("--no-weights",action="store_true")
    args=parser.parse_args()
    args.headless=args.desktop is None
    resolve_layer_options(parser,args,ARCH)
    require(not args.minimal_image or not (args.display or args.cargo_layer or args.reuse_tool_image),"A development layer requires the standard image")
    dest=args.output.absolute()
    require(not os.path.lexists(dest) and dest.name.endswith(".tar.gz"),"Choose a new .tar.gz path")
    cache=args.cache.resolve()
    for path in (dest.resolve(),cache):
        require(not path.is_relative_to(ROOT), "Use a temporary system-drive directory outside the project")
    bin_dir=args.binaries.resolve(strict=True)
    programs={"kithraild":bin_dir/"kithraild","kithrail-vm":bin_dir/"kithrail-vm","kithrail-model":args.model_worker}
    guest=bin_dir/"kithrail-guest"
    for src in (*programs.values(),guest):
        validate_executable(src)
    if args.desktop:
        validate_executable(args.desktop,desktop=True)
        programs["kithrail-desktop"]=args.desktop
    with tempfile.TemporaryDirectory(prefix="kithrail-linux-") as tmp:
        scratch=Path(tmp).resolve()
        app=scratch/"kithrail"
        data=app/"share/kithrail"
        data.mkdir(parents=True)
        for name,src in programs.items():
            copy(src,app/"bin"/name)
        (data/"local-backend").write_text("cpu\n")
        add_model(args,args.native_bin.resolve(strict=True),data,scratch)
        env=dict(os.environ,TMPDIR=str(scratch))
        add_guest(args,guest,data,scratch,cache,env,ARCH)
        notices(ROOT, data, ARCH, args)
        if not args.stock_inference:
            lookup_notices(ROOT/"workers/inference",data,mac=False)
        if args.desktop:
            # Use only lockfile-verified packages from the matching frontend.
            ui=scratch/"dashboard"
            for name in ["package.json","package-lock.json"]:
                copy(ROOT/"desktop"/name,ui/name)
            frontend_packages(ui,env,cache,data,args.offline)
        linux_kit(app,data,args)
        dest.parent.mkdir(parents=True,exist_ok=True)
        expected=archive(app,dest)
        try:
            verify_archive(dest,expected)
        except BaseException:
            dest.unlink(missing_ok=True)
            raise
        print(json.dumps({"name":dest.name,"sha256":sha(dest),"bytes":dest.stat().st_size,"files":len(expected),
                          "arch":ARCH,"version":VERSION,"headless":args.headless,"backend":"cpu"}),flush=True)


if __name__=="__main__":
    main()
