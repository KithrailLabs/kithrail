#!/usr/bin/env python3
"""Vendor registry dependencies from approved Cargo.lock files for offline guests.

No Cargo, build script, procedural macro or package manager runs on the host.
Files are copied into a NEW directory. Add its cargo/ and vendor/ to the
approved tool tree before locking the final image.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path,PurePosixPath
import re
import shutil
import tarfile
import tempfile
import tomllib
import urllib.request
from build_tools import MIB, require, sha, inventory

REGISTRY="registry+https://github.com/rust-lang/crates.io-index"
CONFIG="""[source.crates-io]
replace-with = "kithrail-vendor"
[source.kithrail-vendor]
directory = "/opt/tools/vendor"
[net]
offline = true
"""


def layer_digest(root, *, pilot=False):
    """Bind every Cargo source, path, checksum and executable bit to one reviewed hash."""
    entries=inventory(root, require_tools=False)
    allowed={"cargo", "cargo/config.toml", "vendor"}
    if pilot:
        allowed.add("cargo/pilot.json")
    require(set(k for k in entries if not k.startswith("vendor/"))==allowed and
            all(v["type"]!="link" for v in entries.values()) and
            entries["vendor"]["type"]=="directory" and (root/"cargo/config.toml").read_bytes()==CONFIG.encode(),
            "Unexpected dependency layer contents")
    require(sum(v.get("bytes",0) for v in entries.values())<=8192*MIB, "Dependency layer too large")
    canonical=json.dumps(entries,sort_keys=True,separators=(",",":")).encode()
    return hashlib.sha256(canonical).hexdigest()


def packages(paths):
    result={}
    for path in paths:
        require(path.is_file() and not path.is_symlink() and path.stat().st_size<=16*MIB, "Bad lockfile")
        for dep in tomllib.loads(path.read_text())["package"]:
            if "source" not in dep:continue
            name,version=dep["name"],dep["version"]
            require(dep["source"]==REGISTRY and re.fullmatch(r"[a-zA-Z0-9_-]{1,64}",name)
                    and re.fullmatch(r"\d+\.\d+\.\d+[0-9a-zA-Z.+_-]{0,96}",version)
                    and re.fullmatch("[0-9a-f]{64}",dep["checksum"]), "Only pinned crates.io dependencies are supported")
            key=name+"-"+version
            require(result.setdefault(key,dep)["checksum"]==dep["checksum"],"Conflicting checksums")
            require(len(result)<=8192,"Too many dependencies")
    return result


def vendor(args, folder):
    entries=packages(args.manifest)
    total=0
    downloaded=0
    files=0
    (folder/"vendor").mkdir()
    (folder/"cargo").mkdir()
    (folder/"cargo/config.toml").write_text(CONFIG)
    for key,dep in sorted(entries.items()):
        cached=args.cache/(key+".crate")
        if not cached.exists():
            require(downloaded<args.download_mib*MIB,"Missing cached crate "+key+" or download limit reached")
            with tempfile.TemporaryDirectory(dir=args.cache) as work:
                path=Path(work)/"download"
                url=f"https://static.crates.io/crates/{dep['name']}/{key}.crate"
                print("Fetching",key,flush=True)
                with urllib.request.urlopen(url,timeout=90) as reader,path.open("xb") as out:
                    while block:=reader.read(65536):
                        downloaded+=len(block)
                        require(downloaded<=args.download_mib*MIB,"Exceeded download limit")
                        out.write(block)
                require(sha(path)==dep["checksum"],"Checksum mismatch for "+key)
                os.link(path,cached)
        require(cached.is_file() and not cached.is_symlink() and sha(cached)==dep["checksum"],
                "Unexpected registry package "+key)
        root=folder/"vendor"/key
        root.mkdir()
        checks={}
        with tarfile.open(cached,mode="r|gz") as archive:
            for member in archive:
                path=PurePosixPath(member.name)
                require(path.parts and path.parts[0]==key and ".." not in path.parts and
                        len(member.name)<=1024 and "\\" not in member.name,"Invalid package path")
                if member.isdir():continue
                require(member.isfile() and len(path.parts)>1,"Only regular crate files are supported")
                relative="/".join(path.parts[1:])
                target=root/relative
                target.parent.mkdir(parents=True,exist_ok=True)
                files+=1
                total+=member.size
                require(files<=500000 and total<=args.max_mib*MIB,"Vendor quota exceeded")
                with archive.extractfile(member) as src,target.open("xb") as out:
                    shutil.copyfileobj(src,out)
                target.chmod(0o755 if member.mode&0o111 else 0o644)
                checks[relative]=sha(target)
        with (root/".cargo-checksum.json").open("x") as out:
            json.dump({"package":dep["checksum"],"files":checks},out,sort_keys=True,separators=(",",":"))
    return {"crates":len(entries),"source_bytes":total,"downloads":downloaded,"files":files}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest",action="append",type=Path,required=True,help="An approved Cargo.lock. Repeat to combine workspaces.")
    parser.add_argument("--cache",type=Path,required=True)
    parser.add_argument("--download-mib",type=int,default=0)
    parser.add_argument("--max-mib",type=int,required=True)
    parser.add_argument("--output",type=Path,required=True)
    args=parser.parse_args()
    require(not os.path.lexists(args.output) and args.max_mib>0 and args.download_mib>=0,"Invalid output or budget")
    args.cache.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="kithrail-vendor-") as temp:
        staged=Path(temp)
        report=vendor(args,staged)
        report["sha256"]=layer_digest(staged)
        shutil.copytree(staged,args.output)
        print(json.dumps(report,sort_keys=True))


if __name__=="__main__":
    main()
