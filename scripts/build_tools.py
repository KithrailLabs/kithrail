#!/usr/bin/env python3
"""Lock an operator-curated Linux tool directory and build a read-only ext4 layer.

No downloaded archives are executed. No mount, loop device or root privileges
are needed. The lock describes the full file inventory and must be reviewed
separately from the tool payload before running the build subcommand.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile
import uuid

MIB = 1024 ** 2


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def inventory(root, *, require_tools=True):
    require(root.is_dir() and not root.is_symlink(), "Select a regular tool directory")
    root = root.resolve(strict=True)
    records = {}
    for path in sorted(root.rglob("*")):
        rel = path.relative_to(root).as_posix()
        require(len(rel.encode()) <= 1024 and not any(ord(c)<32 for c in rel), "Malformed path")
        require(not any(part.lower() in {".git", ".env", ".ssh", ".gnupg", ".aws", ".npmrc",
                        ".cargo-credentials", "auth.json", "credentials.toml"}
                        for part in path.relative_to(root).parts), "Private configuration in tools")
        require(not (path.name.lower()=="credentials" and not path.is_dir()),"Private credential file in tools")
        metadata = path.lstat()
        mode = metadata.st_mode
        require(not mode & (stat.S_ISUID | stat.S_ISGID), f"Set-ID entries are unsupported at {rel}")
        if stat.S_ISDIR(mode):
            records[rel] = {"type":"directory"}
        elif stat.S_ISLNK(mode):
            dest = os.readlink(path)
            require(not os.path.isabs(dest) and all(ord(c)>=32 for c in dest)
                    and path.resolve(strict=True).is_relative_to(root), f"External link at {rel}")
            records[rel] = {"type":"link", "to":dest}
        else:
            require(stat.S_ISREG(mode) and metadata.st_nlink == 1, f"Unsupported file at {rel}")
            records[rel] = {"type":"file", "bytes":metadata.st_size,
                            "sha256":sha(path), "executable":bool(mode & 0o111)}
        require(len(records) <= 1_000_000, "Too many files")
    if require_tools:
        require("bin" in records and records["bin"]["type"]=="directory" and any(
            p.startswith("bin/") and info.get("executable") for p,info in records.items()),
            "Include Linux executables under bin/")
    return records


def create_lock(args):
    tools = {}
    for label in args.tool:
        name, delim, version = label.partition("=")
        require(delim and re.fullmatch("[a-zA-Z0-9][a-zA-Z0-9_.-]{0,62}", name) and
                0 < len(version) <= 128 and name not in tools, "Use unique tool=version pairs")
        tools[name]=version
    return dict(version=1, arch=args.arch, toolchains=tools, files=inventory(args.root))


def build(args, stage):
    lock = json.loads(args.lock.read_text())
    base = json.loads((args.image/"image.json").read_text())
    require(lock["version"]==base["version"]==1 and lock["arch"]==base["arch"]
            and base["arch"] in {"aarch64","x86_64"} and lock["toolchains"]
            and not base.get("tools_sha256"), "Use an unlayered image with matching architecture")
    require(16 <= args.max_mib <= 524288, "Invalid layer size")
    require(inventory(args.root)==lock["files"], "Tool directory differs from lock")
    entries = lock["files"]
    # Budget ext4 blocks, directory entries, inodes and a small free margin.
    size = sum(((e.get("bytes",0)+4095)//4096+2)*4096 for e in entries.values())
    mib = max(16, (size*11//10 + MIB-1)//MIB + 8)
    require(mib<=args.max_mib, "Tools exceed the approved layer size")
    require(shutil.disk_usage(stage).free >= (mib*2+64+2048)*MIB,
            f"Need {mib*2+64} MiB for staging and image plus a 2 GiB safety reserve")
    content = stage/"payload"
    content.mkdir()
    # Do not preserve host xattrs, permissions or special files. Recheck all
    # bytes after staging to catch changes during the copy.
    for path, info in sorted(entries.items()):
        dest=content/path
        if info["type"]=="directory":
            dest.mkdir()
            dest.chmod(0o755)
        elif info["type"]=="link":
            dest.symlink_to(info["to"])
        else:
            with (args.root/path).open("rb") as src, dest.open("xb") as dst:
                shutil.copyfileobj(src, dst)
            dest.chmod(0o755 if info["executable"] else 0o644)
            os.utime(dest,(1,1))
    content.chmod(0o755)
    require(inventory(content)==entries, "Staged files differ from lock")
    bundle=stage/"image"
    bundle.mkdir()
    for file, key in [("kernel","kernel_sha256"), ("initramfs.gz","initrd_sha256")]:
        src=args.image/file
        require(src.is_file() and not src.is_symlink(), f"Invalid {file}")
        shutil.copyfile(src,bundle/file)
        require(sha(bundle/file)==base[key], f"Hash mismatch for {file}")
    formatter=shutil.which("mke2fs")
    if not formatter:
        formatter=next((str(p) for p in [Path("/usr/sbin/mke2fs"),
            Path("/opt/homebrew/opt/e2fsprogs/sbin/mke2fs"), Path("/usr/local/opt/e2fsprogs/sbin/mke2fs")]
            if p.is_file()), None)
    require(formatter, "Install e2fsprogs for the host")
    layer=bundle/"tools.ext4"
    lock_hash=sha(args.lock)
    subprocess.run([formatter,"-q","-F","-t","ext4","-b","4096","-m","0",
                    "-N",str(max(1024,len(entries)*2+64)),"-d",content,"-O","^has_journal",
                    "-E","root_owner=0:0,lazy_itable_init=0","-U",str(uuid.UUID(lock_hash[:32])),
                    "-L","kithrail-tools",layer,str(mib)+"M"],
                   check=True, cwd=stage,env={"PATH":"/usr/sbin:/sbin:/usr/bin:/bin","LC_ALL":"C"})
    base.update(tools_sha256=sha(layer), toolchains=lock["toolchains"], tool_lock_sha256=lock_hash)
    (bundle/"image.json").write_text(json.dumps(base,indent=2,sort_keys=True)+"\n")
    for file in bundle.iterdir():
        file.chmod(0o444)
    return bundle


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    actions=parser.add_subparsers(dest="action", required=True)
    lock=actions.add_parser("lock")
    layer=actions.add_parser("build")
    for sub in [lock,layer]:
        sub.add_argument("--root",type=Path,required=True)
        sub.add_argument("--output",type=Path,required=True)
    lock.add_argument("--arch",choices=["aarch64","x86_64"],required=True)
    lock.add_argument("--tool",action="append",required=True)
    layer.add_argument("--image",type=Path,required=True)
    layer.add_argument("--lock",type=Path,required=True)
    layer.add_argument("--max-mib",type=int,required=True)
    args=parser.parse_args()
    require(not os.path.lexists(args.output) and not args.output.resolve().is_relative_to(args.root.resolve()),
            "Choose a new destination outside the tool directory")
    if args.action=="lock":
        value=create_lock(args)
        with args.output.open("x") as file:
            json.dump(value,file,indent=2,sort_keys=True)
            file.write("\n")
        print("Locked",len(value["files"]),"entries. Review before use.",sha(args.output))
    else:
        with tempfile.TemporaryDirectory(prefix="kithrail-layer-") as work:
            artifact=build(args,Path(work).resolve())
            # The staging directory belongs to us. On one filesystem a rename
            # transfers its immutable payload without a third multi-GiB copy.
            args.output.mkdir(parents=True)
            try:
                if artifact.stat().st_dev!=args.output.stat().st_dev:
                    require(shutil.disk_usage(args.output).free>=
                            sum(p.stat().st_size for p in artifact.iterdir())+2048*MIB,
                            "Destination has insufficient free space including a 2 GiB safety reserve")
                for p in sorted(artifact.iterdir(),key=lambda p:p.name=="image.json"):
                    if p.stat().st_dev==args.output.stat().st_dev:
                        p.rename(args.output/p.name)
                    else:
                        target=args.output/p.name
                        shutil.copy2(p,target)
                        require(sha(target)==sha(p),f"Copied image component changed: {p.name}")
            except BaseException:
                shutil.rmtree(args.output)
                raise
            print((args.output/"image.json").read_text(),end="")


if __name__=="__main__":
    main()
