#!/usr/bin/env python3
"""Prepare pinned Linux binaries for the disposable development VM.

This utility only downloads, verifies and extracts data. It runs neither
package installation scripts nor programs from the guest payload.
"""
import argparse
import gzip
import http.client
import io
import json
import os
import re
from pathlib import Path, PurePosixPath
import shutil
import tarfile
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

from build_tools import create_lock, require, sha

LOCK = Path(__file__).resolve().parents[1] / "packaging/devkit-lock.json"
ALPINE = "https://dl-cdn.alpinelinux.org/alpine/v3.23"
RUST = "1.99.1"
USER_AGENT = "Kithrail-Devkit/1 (+https://github.com/KithrailLabs/kithrail)"
BLENDER_PATH = "/release/Blender5.1/blender-5.1.2-linux-x64.tar.xz"
BLENDER_SHA256 = "aaccb355f50183979b698bcce7467103a76261b5fa59f4972295842662a285fb"


def public_mirrors(url, digest):
    # Blender lists these distributors at https://projects.blender.org/infrastructure/mirror/wiki
    # Limit alternate sources to the reviewed archive in packaging/game-lock.json.
    if url == "https://download.blender.org" + BLENDER_PATH and digest == BLENDER_SHA256:
        return ["https://mirrors.ocf.berkeley.edu/blender" + BLENDER_PATH,
                "https://mirror.clarkson.edu/blender" + BLENDER_PATH]
    return []


def download(cache, url, path, digest, maximum):
    # Only the approved source and filename belong in a public log. A
    # redirect, response body or error reason may carry signed parameters.
    mirrors = public_mirrors(url, digest)
    for attempt in range(3):
        source = f"{urllib.parse.urlsplit(url).hostname}/{path.name}"
        request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
        delay = 2 ** attempt
        try:
            with tempfile.TemporaryDirectory(dir=cache) as scratch:
                dest = Path(scratch) / "download"
                with urllib.request.urlopen(request, timeout=180) as reader, dest.open("xb") as out:
                    while data := reader.read(1024 * 1024):
                        require(out.tell() + len(data) <= maximum, "Download exceeds limit for " + source)
                        out.write(data)
                require(sha(dest) == digest, "Hash mismatch for " + source)
                os.link(dest, path)
                return
        except urllib.error.HTTPError as error:
            error.close()
            reason = f"HTTP {error.code}"
            retry = error.code in (408, 429, 500, 502, 503, 504)
            wait = (error.headers or {}).get("Retry-After")
            if wait is None and error.code in (403, 404) and mirrors and attempt < 2:
                print(f"{source} returned {reason}. Using an official Blender mirror.", flush=True)
                url = mirrors.pop(0)
                continue
            if wait is not None:
                # Never retry sooner than requested. Let a future invocation
                # handle a long or date-based delay.
                if re.fullmatch(r"[0-9]{1,2}", wait) and int(wait) <= 30:
                    delay = max(delay, int(wait))
                else:
                    retry = False
        except (urllib.error.URLError, ConnectionError, TimeoutError, http.client.IncompleteRead) as error:
            cause = error.reason if isinstance(error, urllib.error.URLError) else error
            reason = type(cause).__name__
            retry = isinstance(cause, (ConnectionError, TimeoutError, http.client.IncompleteRead))
        message = f"Could not fetch {source} ({reason})"
        if not retry or attempt == 2:
            raise RuntimeError(message) from None
        print(f"{message}. Retrying in {delay}s.", flush=True)
        time.sleep(delay)


def get(cache, url, digest, maximum, offline):
    name = url.rsplit("/",1)[-1]
    require(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._%+~-]*",name) and "?" not in url and "#" not in url
            and url.startswith((ALPINE+"/","https://static.rust-lang.org/dist/",
            "https://deb.debian.org/debian/pool/","https://github.com/godotengine/godot-builds/releases/download/4.7.2-stable/",
            "https://download.blender.org/release/Blender5.1/")),
            "Unapproved package source")
    path=cache/name
    cache.mkdir(parents=True,exist_ok=True)
    if not os.path.lexists(path):
        require(not offline,"Missing cached tool "+name)
        print("Downloading",name,flush=True)
        download(cache,url,path,digest,maximum)
    require(not path.is_symlink() and path.is_file() and path.stat().st_size<=maximum and sha(path)==digest,
            "Invalid cached package "+name)
    return path


def extract(root, tar, item, relative):
    rel=PurePosixPath(relative)
    require(not rel.is_absolute() and ".." not in rel.parts and rel.parts, "Invalid package path")
    dest=root/rel
    dest.parent.mkdir(parents=True,exist_ok=True)
    require(dest.parent.resolve().is_relative_to(root) and not os.path.lexists(dest),"Unexpected package conflict "+relative)
    if item.issym():
        target=PurePosixPath(item.linkname)
        require(not target.is_absolute() and ".." not in target.parts,"External link "+relative)
        dest.symlink_to(target)
        return
    require(item.isfile() and item.size<=1024**3,"Unexpected package entry")
    with tar.extractfile(item) as source,dest.open("xb") as out:
        shutil.copyfileobj(source,out)
    dest.chmod(0o755 if item.mode&0o111 else 0o644)


def compiler_file(package, arch, rel):
    """Select the C compiler and tools for the guest's musl ABI.

    Only consume regular data and internal relative shared-library links.
    The APK also contains hard links and an absolute link into /lib. The
    guest already supplies its own loader, so never import those aliases.
    """
    triple = arch+"-alpine-linux-musl"
    if package == "gcc":
        if rel in ("bin/"+triple+"-gcc", "bin/cpp") or rel.startswith("lib/gcc/"):
            return rel
        if rel.startswith("libexec/gcc/") and rel.rsplit("/",1)[-1] in (
                "cc1", "collect2", "lto-wrapper", "lto1", "liblto_plugin.so"):
            return rel
        if rel in ("lib/libatomic.a", "lib/libgomp.a", "lib/libitm.a"):
            return rel
    if package == "openssl-dev" and rel.startswith("include/openssl/") and rel.endswith(".h"):
        return "openssl/"+rel
    if package == "openssl-libs-static" and rel in ("lib/libcrypto.a", "lib/libssl.a"):
        return "openssl/"+rel
    if package == "musl-dev":
        if rel.startswith("include/") or (rel.startswith("lib/") and rel.endswith((".a", ".o"))):
            return rel
    if package == "binutils":
        prefix = triple+"/bin/"
        if rel.startswith(prefix) and rel[len(prefix):] in {
                "ar", "as", "ld", "nm", "objcopy", "objdump", "ranlib", "readelf", "strip"}:
            return "bin/"+rel[len(prefix):]
        if rel.startswith("lib/ldscripts/"):
            return rel
    return None


def compiler_driver(root, arch):
    """Supply compiler paths rooted in the read-only image, never the project."""
    compiler = arch+"-alpine-linux-musl-gcc"
    for tool in [compiler,"as","ld","ar","ranlib"]:
        require((root/"bin"/tool).is_file(), "Missing C tool "+tool)
    require((root/"include/stdint.h").is_file(), "Missing libc headers")
    driver = root/"bin/gcc"
    with driver.open("x") as f:
        f.write("#!/bin/sh\n"
                "export C_INCLUDE_PATH=/opt/tools/include\n"
                "export LIBRARY_PATH=/opt/tools/lib:/usr/lib\n"
                f'exec /opt/tools/bin/{compiler} "$@"\n')
    driver.chmod(0o755)
    (root/"bin/cc").symlink_to("gcc")


def alpine(root, pkg, path, arch):
    with tarfile.open(fileobj=io.BytesIO(gzip.decompress(path.read_bytes())),mode="r:",ignore_zeros=True) as tar:
        for item in tar:
            if item.isdir() or item.islnk():continue
            rel=item.name.removeprefix("./").removeprefix("usr/")
            native=compiler_file(pkg["name"],arch,rel)
            if native:
                rel=native
            elif pkg["name"] in ("openssl-dev", "openssl-libs-static"):
                # Only headers and static libraries in the private prefix.
                continue
            elif pkg["name"]=="musl-dev" and rel=="lib/libc.so":
                continue
            elif rel.startswith("bin/"):
                if rel.split("/")[-1] not in ("bash","git","python","python3","python3.12","make","diff","cmp","diff3","patch","pkg-config","pkgconf","Xvfb","xkbcomp"):continue
            elif rel.startswith("lib/lib") and ".so" in rel:pass
            elif rel.startswith("lib/python3.12/") and "__pycache__" not in rel:pass
            elif rel.startswith(("share/licenses/","share/X11/","share/drirc.d/")):pass
            elif rel in ("lib/dri/libdril_dri.so","lib/dri/swrast_dri.so"):pass
            else:continue
            extract(root,tar,item,rel)


def rust(root, component, path, target):
    section=component if component!="rust-std" else "rust-std-"+target
    with tarfile.open(path,mode="r|xz") as tar:
        for item in tar:
            if item.isdir():continue
            rel=item.name.split("/",1)[-1]
            if rel.startswith(("COPYRIGHT","LICENSE-")):
                extract(root,tar,item,"share/licenses/"+component+"/"+rel)
            elif rel.startswith((section+"/lib/",section+"/bin/")):
                name=rel[len(section)+1:]
                if name.startswith(("bin/rust-gdb","bin/rust-lldb","lib/rustlib/etc/")):continue
                extract(root,tar,item,name)


def prepare(args, *, scripts_only=False):
    data=json.loads(LOCK.read_text())[args.arch]
    target=args.arch+"-unknown-linux-musl"
    entries={}
    packages = {p["name"]:p for p in data["alpine"]}
    # The x86 game layer already supplies Debian's GNU C compiler with
    # glibc headers. Never put a second ABI on that guest's search path.
    native = data.pop("native")
    musl = not scripts_only and not (args.game and args.arch == "x86_64")
    if musl:
        for pkg in native:
            require(pkg["name"] not in packages,"Duplicate compiler dependency")
            packages[pkg["name"]]=pkg
    if args.display:
        for pkg in json.loads(LOCK.with_name("display-lock.json").read_text())[args.arch]:
            name=pkg["name"]
            require(name not in packages or packages[name]["sha256"]==pkg["sha256"],"Display dependency conflict")
            packages[name]=pkg
        entries["display"]="xvfb-software"
    data["alpine"]=list(packages.values())
    for pkg in data["alpine"]:
        file=f"{pkg['name']}-{pkg['version']}.apk"
        repo=pkg.get("repo","main")
        require(repo in ("main","community"),"Unknown Alpine release channel")
        source=get(args.cache/args.arch,f"{ALPINE}/{repo}/{args.arch}/{file}",pkg["sha256"],pkg["bytes"],args.offline)
        alpine(args.root,pkg,source,args.arch)
        if pkg["name"] in ["git","bash","make","python3"]:
            entries[pkg["name"]]=pkg["version"].split("-r")[0]
    if scripts_only:
        # A diagnostic can render a built-in scene without a project SDK.
        # Retain the ordinary small image when no renderer was requested.
        if args.game:
            import game_tools
            entries.update(game_tools.install(args, runtime_only=True))
        del data["rust"]
        (args.root/"share").mkdir(exist_ok=True)
        (args.root/"share/devkit.json").write_text(json.dumps(data,indent=2)+"\n")
        return entries
    if musl:
        compiler_driver(args.root,args.arch)
        entries["cc"]=packages["gcc"]["version"].split("-r")[0]
    if args.game:
        import game_tools
        entries.update(game_tools.install(args))
        if args.arch=="x86_64":
            target=args.arch+"-unknown-linux-gnu"
            data["rust"]=json.loads(game_tools.LOCK.read_text())[args.arch]["rust"]
    for needed in ("lib/libcrypto.a", "lib/libssl.a", "include/openssl/opensslv.h",
                   "include/openssl/configuration.h"):
        require((args.root/"openssl"/needed).is_file(), "Missing OpenSSL development file "+needed)
    entries["openssl-static"]="3.5"
    for name,entry in data["rust"].items():
        cache=args.cache/"graphics"/args.arch if target.endswith("-gnu") else args.cache
        path=get(cache,entry["url"],entry["sha256"],192*1024*1024,args.offline)
        rust(args.root,name,path,target)
    linker=f"lib/rustlib/{target}/bin/rust-lld"
    require((args.root/linker).is_file(),"Missing the self-contained Rust linker")
    if target.endswith("-musl"):
        (args.root/"bin/rust-lld").symlink_to("../"+linker)
    entries["rust"]=RUST
    (args.root/"share/devkit.json").write_text(json.dumps(data,indent=2)+"\n")
    return entries


def attach_layer(root,folder,digest,*,pilot=False):
    from cargo_layer import layer_digest
    require(digest and layer_digest(folder,pilot=pilot)==digest,
            "Cargo layer does not match its approved digest")
    # Verify the staged copy too. Only move a complete, verified registry into
    # the tool tree. No handler or package script ever runs during this step.
    with tempfile.TemporaryDirectory(prefix="kr-verify-",dir=root.parent) as tmp:
        verified=Path(tmp)/"layer"
        shutil.copytree(folder,verified,symlinks=True)
        require(layer_digest(verified,pilot=pilot)==digest,"Cargo layer changed during copy")
        for name in ["cargo","vendor"]:
            require(not os.path.lexists(root/name),"Duplicate dependency layer")
            (verified/name).rename(root/name)


def attach_pilot(root,folder,digest):
    # The per-project receipt and registry are private build inputs.
    from pilot_dependencies import reviewed_pilot
    spec=reviewed_pilot()
    attach_layer(root,folder,digest,pilot=True)
    info=json.loads((root/"cargo/pilot.json").read_text())
    require(info["bases"]=={r["name"]:r["revision"] for r in spec["repos"]} and
            info["studio"]==spec["toolchains"]["studio"] and info["manifests"]==spec["dependencies"],
            "Dependencies do not match the pilot revisions")
    return info["studio"]


def layer_options(parser):
    source=parser.add_mutually_exclusive_group()
    source.add_argument("--pilot",type=Path,help="Include the registry prepared by pilot_dependencies.py and the full x86-64 game tools")
    source.add_argument("--studio-registry",type=Path,help="Add the pinned Studio registry and Godot for portable export and viewer tests")
    source.add_argument("--cargo-layer",type=Path,help="Include a reviewed registry prepared by cargo_layer.py")
    parser.add_argument("--pilot-sha256",help="Expected digest from the reviewed, private pilot_dependencies.py run")
    parser.add_argument("--cargo-sha256",help="Expected digest printed by cargo_layer.py")
    parser.add_argument("--game",action="store_true",help="Include standard Godot 4.7.2 and private software graphics")
    parser.add_argument("--blender",action="store_true",help="Also include Blender 5.1.2 for Linux x86-64")
    parser.add_argument("--display",action="store_true",help="Include Xvfb, X11 and software rendering")


def resolve_layer_options(parser,args,arch):
    if getattr(args, "no_compiler", False) and (args.cargo_layer or args.pilot or args.studio_registry):
        parser.error("--no-compiler excludes project registries")
    if bool(args.cargo_layer)!=bool(args.cargo_sha256):
        parser.error("Use --cargo-layer with --cargo-sha256")
    if args.pilot or args.studio_registry:
        if not re.fullmatch("[a-f0-9]{64}",args.pilot_sha256 or ""):
            parser.error("Supply --pilot-sha256 for the reviewed private registry")
    elif args.pilot_sha256 is not None:
        parser.error("Use --pilot-sha256 only with --pilot or --studio-registry")
    if args.pilot:args.blender=True
    if args.blender and arch!="x86_64":
        parser.error("Blender and the game pilot require an x86-64 Linux worker")
    if args.studio_registry or args.blender:args.game=True
    if args.game:args.display=True


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arch",choices=["aarch64","x86_64"],required=True)
    parser.add_argument("--offline",action="store_true")
    parser.add_argument("--no-compiler", "--scripts-only", action="store_true",
                        help="Python, shell, Git and Make without a compiler or registry. Optional --display, --game or --blender.")
    layer_options(parser)
    parser.add_argument("--cache",type=Path,required=True)
    parser.add_argument("--root",type=Path,required=True,help="New tool directory")
    parser.add_argument("--lock",type=Path,required=True,help="New inventory path outside the tool directory")
    args=parser.parse_args()
    resolve_layer_options(parser,args,args.arch)
    require(not os.path.lexists(args.root) and not os.path.lexists(args.lock) and not args.lock.resolve().is_relative_to(args.root.resolve()),"New distinct destinations required")
    args.root.mkdir()
    args.root=args.root.resolve()
    tools=prepare(args, scripts_only=args.no_compiler)
    registry=args.pilot or args.studio_registry
    if registry:tools["studio"]=attach_pilot(args.root,registry,args.pilot_sha256)
    if args.cargo_layer:
        attach_layer(args.root,args.cargo_layer,args.cargo_sha256)
        tools["vendor"]=args.cargo_sha256
    args.tool=[name+"="+v for name,v in tools.items()]
    inventory=create_lock(args)
    with args.lock.open("x") as file:
        json.dump(inventory,file,indent=2,sort_keys=True)
        file.write("\n")
    print("Prepared",tools, "in",len(inventory["files"]),"entries")


if __name__=="__main__":
    main()
