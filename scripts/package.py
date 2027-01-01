#!/usr/bin/env python3
"""Build Kithrail in a temporary source tree and install into a NEW destination.

macOS creates a self-contained .app. Linux creates a relocatable user prefix
and a separate host-policy kit. This script never makes systemd or Git changes.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
APPLE = sys.platform == "darwin"
ELF_MACHINES = {"aarch64": 183, "x86_64": 62}
VERSION = tomllib.loads((ROOT/"Cargo.toml").read_text())["workspace"]["package"]["version"]
IGNORE = shutil.ignore_patterns(".git", ".DS_Store", "dist", "gen", "node_modules",
                                "target", ".*.swp", "*.log", "__pycache__")


def native_arch(system, machine, backend):
    if system == "darwin" and machine == "arm64" and backend in {"cpu", "metal"}:
        return "aarch64"
    if system == "linux" and machine in ELF_MACHINES:
        if backend == "cpu" or (backend == "cuda" and machine == "x86_64"):
            return machine
    raise ValueError("Use Apple Silicon (CPU or Metal), Linux ARM64 (CPU) or Linux x86-64 (CPU or CUDA)")


def check_linux_header(header, arch, name, *, kernel=False):
    """Check target identity before executing build output or sealing a receipt."""
    if not isinstance(arch, str) or arch not in ELF_MACHINES:
        raise ValueError("Unsupported Linux architecture")
    if kernel and arch == "aarch64":
        # The ARM64 boot Image header encodes endianness and page size in flags[2:0].
        if len(header) < 64 or header[56:60] != b"ARMd" or (header[24] & 7) != 2:
            raise ValueError("Expected a little-endian ARM64 Linux Image with 4 KiB pages")
    elif (len(header) < 64 or header[:7] != b"\x7fELF\x02\x01\x01"
          or int.from_bytes(header[16:18], "little") not in (2, 3)
          or int.from_bytes(header[18:20], "little") != ELF_MACHINES[arch]):
        raise ValueError(f"Expected a Linux {arch} ELF64 executable at {name}")


def check_linux_file(path, arch, *, kernel=False):
    with path.open("rb") as stream:
        check_linux_header(stream.read(64), arch, path.name, kernel=kernel)


def run(argv, *, cwd=None, env=None):
    print("+", *(str(x) for x in argv), flush=True)
    subprocess.run(argv, cwd=cwd, env=env, check=True)


def sha(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        while data := stream.read(1024 * 1024):
            h.update(data)
    return h.hexdigest()


def copy(src, dst):
    dst.parent.mkdir(exist_ok=True, parents=True)
    shutil.copyfile(src, dst)
    dst.chmod(0o755 if os.access(src, os.X_OK) else 0o644)


def desktop_icon(scratch, destination):
    folder = scratch / "Kithrail.iconset"
    folder.mkdir()
    svg = ROOT / "desktop/src-tauri/icons/app.svg"
    for size in [16, 32, 128, 256, 512]:
        for scale in [1, 2]:
            suffix = "@2x" if scale == 2 else ""
            name = folder / f"icon_{size}x{size}{suffix}.png"
            run(["rsvg-convert", "-w", str(size * scale), "-h", str(size * scale), "-o", name, svg])
    run(["iconutil", "-c", "icns", folder, "-o", destination])


LOCAL_TEAM = ("qwen3-0.6b-q8", "qwen2.5-coder-1.5b-q4", "qwen3-1.7b-q8", "qwen3-4b-q4")


def install_file(src, dst):
    """Use independent APFS copies for large immutable assets when possible."""
    src, dst = Path(src), Path(dst)
    if APPLE and not dst.exists() and src.stat().st_size >= 32 * 1024 * 1024:
        result = subprocess.run(["/bin/cp", "-c", src.absolute(), dst.absolute()],
                                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        if not result.returncode:
            return dst
    return shutil.copy2(src, dst)


def add_model(args, app_bin, data, scratch):
    daemon = app_bin / "kithraild"
    # Query the executable so the signed catalog is checked before choosing
    # any files. A team is always supplied locally and never auto-downloaded.
    catalog = {m["name"]: m for m in json.loads(subprocess.check_output([daemon, "catalog"]))}
    names = LOCAL_TEAM if args.team_weights else (LOCAL_TEAM[:1] if args.weights or getattr(args, "include_orchestrator", False) else ())
    for name in names:
        model = catalog[name]
        path = args.team_weights / model["file"] if args.team_weights else args.weights
        if not path:
            result = subprocess.check_output([daemon, "--home", scratch / "models-tmp",
                                              "provision", "--quota-mib", "611"])
            path = Path(json.loads(result)["weights"])
        if not path.is_file() or path.is_symlink() or path.stat().st_size != model["bytes"]:
            raise ValueError(f"Missing or invalid weights for {name}")
        target = data / "models" / model["file"]
        target.parent.mkdir(exist_ok=True, parents=True)
        install_file(path, target)
        target.chmod(0o644)
        if target.is_symlink() or target.stat().st_size != model["bytes"] or sha(target) != model["sha256"]:
            raise ValueError(f"Packaged model {name} does not match the signed catalog")
    copy(ROOT / "crates/inference/catalog.json", data / "catalog.json")


def frontend_packages(ui, env, cache, data, offline):
    run(["npm", "ci", "--cache", cache / "npm", "--no-audit", "--no-fund", "--ignore-scripts"]
        + (["--offline"] if offline else []), cwd=ui, env=env)
    for name in ["@fontsource-variable/inter", "@fontsource-variable/jetbrains-mono",
                 "@lucide/svelte", "svelte", "@tauri-apps/api"]:
        package = ui / "node_modules" / name
        notices = [p for p in package.glob("LICENSE*") if p.is_file() and not p.is_symlink()]
        if not notices:
            raise ValueError(f"Missing frontend license for {name}")
        for item in notices:
            copy(item, data / "licenses" / (name.replace("/", "-") + "-" + item.name))


def frontend(src, env, cache, data, offline):
    ui = src / "desktop"
    frontend_packages(ui, env, cache, data, offline)
    run(["npm", "run", "check"], cwd=ui, env=env)
    run(["npm", "run", "build"], cwd=ui, env=env)


def lookup_notices(worker, data, *, mac=APPLE):
    # Ship the precise local modification beside the engine notices.
    copy(ROOT/"scripts/model_build.py",data/"licenses/mistralrs/model_build.py")
    copy(worker/"lookup.rs",data/"licenses/mistralrs/lookup.rs")
    if mac:
        for source in ("pages.rs", "arm.rs", "arm_k.rs"):
            copy(worker/source,data/"licenses/candle-core"/source)


def source_revision():
    """Never use a local remote URL, credentials or a parent project's revision."""
    if (ROOT / ".git").exists() and shutil.which("git"):
        result = subprocess.run(["git", "-C", ROOT, "rev-parse", "--verify", "HEAD"],
                                text=True, capture_output=True)
        revision = result.stdout.strip()
        if result.returncode == 0 and re.fullmatch("[0-9a-f]{40}", revision):
            return revision
    return "main"


def rewrite_guide_links(data, pathname, revision):
    """Keep guides and samples offline. Point source references at the public tree."""
    import posixpath
    from urllib.parse import quote, urlsplit

    def resolve(match):
        prefix, target = match.groups()
        link = urlsplit(target)
        if link.scheme == "https" and link.hostname and not link.username and not link.password:
            return match[0]
        if link.scheme or link.netloc or "%" in target or "\\" in target:
            raise ValueError(f"Unsafe link in {pathname}: {target}")
        key = posixpath.normpath(posixpath.join(posixpath.dirname(pathname), target))
        root = key.split("/", 1)[0]
        if root in ("", ".."):
            raise ValueError(f"Unsafe relative link in {pathname}: {target}")
        # Source directories like desktop/ can also exist in a bundle but
        # contain only the icon. Only complete example directories are local.
        local = data / key
        if local.resolve() != local.absolute():
            raise ValueError(f"Symlink in guide link in {pathname}: {target}")
        if local.is_file() or (root == "examples" and local.is_dir()):
            return match[0]
        source = ROOT / key
        if (root not in {".github", "crates", "desktop", "packaging", "scripts", "workers"}
                or not source.exists() or source.resolve() != source):
            raise ValueError(f"Missing guide resource in {pathname}: {target}")
        kind = "tree" if source.is_dir() else "blob"
        return f"{prefix}https://github.com/KithrailLabs/kithrail/{kind}/{revision}/{quote(key)}"

    path = data / pathname
    text = path.read_text(encoding="utf-8")
    updated = re.sub(r'(\]\(|(?:href|src)=")([^#)"\s]+)(?=[#)"])', resolve, text)
    if text != updated:
        path.write_text(updated, encoding="utf-8")


def reference_files():
    """Shared allowlist for packaging and the independent bundle checker."""
    return (
        "README.md", "SECURITY.md", "desktop/src-tauri/icons/app.svg", "docs/images/kithrail-network.svg",
        "docs/images/core-on-dark.svg", "docs/images/core-on-light.svg",
        "docs/getting-started.md", "docs/continuous-work.md", "docs/focus.md", "docs/models.md",
        "docs/contributions.md", "docs/native-builds.md", "docs/project-controls.md",
        "docs/public-work.md",
        "docs/product-promises.md", "docs/promise-verification.md",
        "docs/research/ai-tool-friction.md", "docs/research/ai-tool-issue-sample.md",
        "docs/research/blockchain-friction.md",
        "docs/THIRD_PARTY.md", "docs/operations.md", "docs/verification.md", "docs/kithrail/CORE.md",
        "docs/kithrail/CORE_SOAK.md",
        "docs/security.md", "docs/peer-trial.md", "docs/v2-scope.md",
        "packaging/macos/node_service.py",
        "scripts/fleet_soak.py", "scripts/soak.py", "scripts/verify_core_soak.py",
        "scripts/verify_qualification.py",
        "scripts/test_fleet.py", "scripts/team_trial.py", "scripts/team_series.py",
        "scripts/verify_team_results.py", "scripts/verify_scale.py", "scripts/verify_peer_restart.py",
        "scripts/verify_multiproject.py", "scripts/verify_peer_upgrade.py",
        "scripts/verify_backlog.py", "scripts/verify_maintenance.py",
        "scripts/verify_distributed_team.py", "scripts/trial_repository.py",
        "scripts/verify_ollama.py", "scripts/verify_public_source.py",
        "examples/game-pilot.json", "examples/game-exports.json", "examples/kithrail.json",
        "examples/kithrail-regression.json", "examples/kithrail-regression.txt", "examples/kithrail-scheduler.json",
        "examples/search/check_search.py", "examples/search/search.py",
        "examples/station/README.md",
        "examples/station/prop.kithrail.json", "examples/station/station.rs",
        "examples/station/Preview.gd", "scripts/install_cursor.py", "scripts/verify_install.py", "scripts/verify_snapshot.py",
        "workers/cursor/package.json", "workers/cursor/package-lock.json",
        "workers/cursor/tsconfig.json", "workers/cursor/src/main.ts",
        "workers/cursor/src/turn.ts", "workers/cursor/tests/turn.mjs",
        "packaging/licenses/Apache-2.0.txt", "packaging/licenses/GPL-2.0.txt",
        "packaging/licenses/GPL-3.0.txt", "packaging/licenses/Godot-4.7.2-third-party.txt",
        "packaging/licenses/Godot-4.7.2.txt", "packaging/licenses/LGPL-2.1.txt",
        "packaging/licenses/LGPL-3.0.txt", "packaging/licenses/mistralrs-0.8.1.txt",
    )


def copy_reference_files(data):
    """Ship the reviewed guides, scripts and terms without untracked local files."""
    files = reference_files()
    for pathname in files:
        source = ROOT / pathname
        if source.resolve() != source or not source.is_file():
            raise ValueError(f"Expected a regular packaged resource: {pathname}")
        copy(source, data / pathname)
    revision = source_revision()
    for pathname in files:
        if pathname.endswith(".md"):
            rewrite_guide_links(data, pathname, revision)


def notices(src, data, arch):
    out = data / "licenses"
    out.mkdir(exist_ok=True, parents=True)
    selected=set()
    for name, path in [("runtime",src),("models",src/"workers/inference")]:
        copy(path/"Cargo.lock",out/(name+"-Cargo.lock"))
        selected.update(n+"-"+v for n,v in re.findall(r'name = "([^"]+)"\nversion = "([^"]+)"', (path/"Cargo.lock").read_text()))
    registry = Path(os.environ.get("CARGO_HOME",Path.home()/".cargo"))/"registry/src"
    licenses = {}
    for tree in [*registry.glob("*/"), src/"crates/core/vendor"]:
        for package in tree.glob("*/"):
            if package.name not in selected:
                continue
            for item in package.iterdir():
                if not item.name.upper().startswith(("COPYING", "LICENSE", "LICENCE", "NOTICE")):
                    continue
                if (not item.is_symlink() and item.is_file() and item.stat().st_size <= 512*1024
                        and item.suffix.lower() not in (".rs", ".py", ".toml")):
                    licenses.setdefault(item.read_bytes(),set()).add(package.name + " " + item.name)
    # Preserve the actual license text including package-specific notices.
    with (out/"rust-dependencies.txt").open("wb") as stream:
        for text,names in sorted(licenses.items(),key=lambda kv:sorted(kv[1])):
            stream.write(("\n"+"\n".join(sorted(names))+"\n\n").encode())
            stream.write(text+b"\n")
    copy_reference_files(data)
    from build_guest import SUMS, VERSION as alpine
    images = [f"alpine-virt-{alpine}-{arch}.iso", f"alpine-minirootfs-{alpine}-{arch}.tar.gz"]
    sources = [{"source":f"https://dl-cdn.alpinelinux.org/alpine/v3.23/releases/{arch}/{file}",
                "sha256":digest} for file,digest in zip(images,SUMS[arch])]
    (out/"guest-sources.json").write_text(json.dumps(sources, indent=2)+"\n")


APPLE_CONFIG = "desktop/src-tauri/tauri.conf.json"


def apple_build():
    """Use the same build counter for native packaging and Tauri."""
    config = json.loads((ROOT / APPLE_CONFIG).read_bytes())
    build = config["bundle"]["macOS"].get("bundleVersion")
    if (config["version"] != VERSION or not isinstance(build, str)
            or not re.fullmatch(r"[1-9][0-9]{0,3}", build)):
        raise ValueError("Check the desktop version and macOS build counter")
    return build


def apple_bundle(args, bundle, scratch):
    contents = bundle/"Contents"
    app_bin = contents/"MacOS"
    info = {"CFBundleIdentifier":"com.kithraillabs.kithrail","CFBundleName":"Kithrail",
            "CFBundleDisplayName":"Kithrail","CFBundleExecutable":"Kithrail","CFBundlePackageType":"APPL",
            "CFBundleInfoDictionaryVersion":"6.0","CFBundleShortVersionString":VERSION,
            "CFBundleVersion":apple_build(),"CFBundleIconFile":"Kithrail.icns","LSMinimumSystemVersion":"13.0",
            "LSApplicationCategoryType":"public.app-category.developer-tools",
            "NSHighResolutionCapable":True,"NSPrincipalClass":"NSApplication",
            "NSBonjourServices":["_kithfleet._tcp"],
            "NSLocalNetworkUsageDescription":"Connect to trusted Kithrail peers and find devices you approve for private workforce reports."}
    (contents/"Info.plist").write_bytes(plistlib.dumps(info))
    desktop_icon(scratch,contents/"Resources/Kithrail.icns")
    sign = ["codesign","--force","--sign",args.identity]
    if args.identity != "-":
        sign.extend(["--timestamp","--options","runtime"])
    for item in app_bin.iterdir():
        linked = subprocess.check_output(["otool","-L",item],text=True).splitlines()[1:]
        for dep in linked:
            if not dep.lstrip().startswith(("/usr/lib/","/System/Library/")):
                raise ValueError("Non-system dynamic dependency: "+dep)
        if item.name == "kithrail-vm":
            run([*sign,"--entitlements",HERE/"virtualization.entitlements",item])
        else:
            run([*sign,item])
    run([*sign,bundle])
    run(["codesign","--verify","--deep","--strict",bundle])


def linux_kit(bundle, data, args, arch="x86_64"):
    # The separate transfer-kit builder still supports only x86-64.
    if json.loads((data/"image/image.json").read_bytes())["arch"] != arch:
        raise ValueError("Linux guest image and package architectures differ")
    check_linux_file(data/"image/kernel", arch, kernel=True)
    for program in (bundle/"bin").iterdir():
        check_linux_file(program, arch)
    kit = bundle/"host"
    shutil.copytree(ROOT/"packaging/linux",kit,ignore=IGNORE)
    shutil.move(data/"image",kit/"image")
    copy(bundle/"bin/kithrail-vm",kit/"kithrail-vm")
    if not args.headless:
        copy(ROOT/"desktop/src-tauri/icons/icon.png",bundle/"share/icons/hicolor/512x512/apps/kithrail.png")
        file = bundle/"share/applications/kithrail.desktop"
        file.parent.mkdir(parents=True,exist_ok=True)
        file.write_text("[Desktop Entry]\nType=Application\nName=Kithrail\nExec=kithrail-desktop\nIcon=kithrail\nCategories=Development;\n")


def cached_tools_option(parser):
    parser.add_argument("--reuse-tool-image",nargs=2,metavar=("IMAGE_DIR","MANIFEST_SHA256"),
        help="Reuse only the tools disk of an approved image if its inventory matches the current lock")


def reuse_tools(supplied,image,inventory,max_mib):
    """Use an operator-pinned tools disk. Never inherit a kernel or a guest agent."""
    folder,expected=supplied
    folder=Path(folder)
    manifest=folder/"image.json"
    layer=folder/"tools.ext4"
    if not re.fullmatch("[0-9a-f]{64}",expected) or folder.is_symlink() or any(
            p.is_symlink() or not p.is_file() for p in [manifest,layer]):
        raise ValueError("Use an approved image directory and the trusted SHA-256 of its image.json")
    if manifest.stat().st_size>65536 or not 0<layer.stat().st_size<=max_mib*1048576:
        raise ValueError("Cached image exceeds the configured size limit")
    raw=manifest.read_bytes()
    if hashlib.sha256(raw).hexdigest()!=expected:
        raise ValueError("Cached image manifest does not match its approved digest")
    cached=json.loads(raw)
    current=json.loads((image/"image.json").read_text())
    lock=json.loads(inventory.read_text())
    if not (cached["version"]==current["version"]==lock["version"]==1 and
            cached["arch"]==current["arch"]==lock["arch"] and
            cached["toolchains"]==lock["toolchains"] and cached["tool_lock_sha256"]==sha(inventory)):
        raise ValueError("Cached tools do not match the current inventory or target")
    dest=image/"tools.ext4"
    if os.path.lexists(dest) or current.get("tools_sha256"):
        raise ValueError("Use a fresh base appliance")
    install_file(layer,dest)
    if dest.is_symlink() or sha(dest)!=cached["tools_sha256"]:
        dest.unlink()
        raise ValueError("Tools disk does not match the approved digest")
    dest.chmod(0o444)
    for key in ["tools_sha256","tool_lock_sha256","toolchains"]:
        current[key]=cached[key]
    updated=image/"image.json"
    updated.chmod(0o600)
    updated.write_text(json.dumps(current,indent=2,sort_keys=True)+"\n")
    updated.chmod(0o444)


def add_guest(args,guest,data,scratch,cache,env,arch):
    run([sys.executable,"-B",HERE/"build_guest.py","--binary",guest,"--arch",arch,
         "--cache",cache/"guest","--output",data/"image"]+(["--offline"] if args.offline else []),env=env)
    if not args.minimal_image:
        tool_root=scratch/"tools"
        inventory=scratch/"tools.lock"
        options=[f"--{flag}" for flag in ("display","game","blender","offline") if getattr(args,flag)]
        if args.pilot_sha256:options.extend(["--pilot-sha256",args.pilot_sha256])
        if args.pilot:options.extend(["--pilot",args.pilot.resolve(strict=True)])
        if args.studio_registry:options.extend(["--studio-registry",args.studio_registry.resolve(strict=True)])
        if args.cargo_layer:
            options.extend(["--cargo-layer",args.cargo_layer.resolve(strict=True),"--cargo-sha256",args.cargo_sha256])
        max_mib=4600 if args.blender else 3100 if args.game else 2500 if args.display else 1800
        if args.cargo_layer:max_mib+=2600
        run([sys.executable,"-B",HERE/"devkit.py","--arch",arch,"--root",tool_root,"--cache",cache/"toolcache",
             "--lock",inventory]+options, env=env)
        if args.reuse_tool_image:
            reuse_tools(args.reuse_tool_image,data/"image",inventory,max_mib)
        else:
            base=scratch/"base"
            shutil.move(data/"image",base)
            run([sys.executable,"-B",HERE/"build_tools.py","build","--root",tool_root,"--lock",inventory,
                 "--image",base,"--output",data/"image","--max-mib",str(max_mib)],env=env)
            shutil.rmtree(base)
        copy(inventory,data/"tools.lock")
        copy(ROOT/"packaging/devkit-lock.json",data/"devkit-lock.json")
        if args.display:
            copy(ROOT/"packaging/display-lock.json",data/"display-lock.json")
        if args.game:
            copy(ROOT/"packaging/game-lock.json",data/"game-lock.json")
        shutil.copytree(tool_root/"share/licenses",data/"licenses"/"tools",dirs_exist_ok=True)
        # Both trees are disposable and private to this packaging step.
        shutil.rmtree(tool_root)


def stage_sources(root, src):
    """Give Cargo fresh source timestamps even when packaging an older export."""
    for name in ["Cargo.toml","Cargo.lock","scripts/check_threads.rs"]:
        copy(root/name,src/name)
    # The target directories survive this temporary tree. copytree's default
    # copy2 preserves archive timestamps, so Cargo can reuse a different
    # revision of a path dependency with the same package name and version.
    for name in ["crates","desktop","examples","workers/inference"]:
        shutil.copytree(root/name,src/name,ignore=IGNORE,copy_function=shutil.copy)


def assemble(args, scratch):
    cache = (args.cache or scratch/"cache").resolve()
    if cache == ROOT or ROOT in cache.parents:
        raise ValueError("Use a build cache outside the source project")
    cache.mkdir(mode=0o700,exist_ok=True,parents=True)
    src = scratch/"src"
    stage_sources(ROOT,src)
    bundle = scratch/("Kithrail.app" if APPLE else "kithrail")
    if APPLE:
        app_bin = bundle/"Contents/MacOS"
        data = bundle/"Contents/Resources/kithrail"
    else:
        app_bin = bundle/"bin"
        data = bundle/"share/kithrail"
    data.mkdir(parents=True)
    env = os.environ.copy()
    if APPLE:
        # Use the native SQLCipher crypto provider. No Homebrew runtime paths.
        for key in ("OPENSSL_DIR","OPENSSL_LIB_DIR","OPENSSL_INCLUDE_DIR"):
            env.pop(key,None)
    build = cache/"target"
    env.update(CARGO_TARGET_DIR=str(build), CARGO_INCREMENTAL="0", TMPDIR=str(scratch),
               CLANG_MODULE_CACHE_PATH=str(cache/"clang"), SWIFT_MODULE_CACHE_PATH=str(cache/"swift"))
    cargo = ["cargo","build","--release","--locked"] + (["--offline"] if args.offline else [])
    packages = ["kithraild","kithrail-isolation"]
    if not args.headless:
        frontend(src,env,cache,data,args.offline)
        packages.append("kithrail-desktop")
    run(cargo+[arg for p in packages for arg in ("-p",p)],cwd=src,env=env)
    for name in ["kithraild","kithrail-vm"]+([] if args.headless else ["kithrail-desktop"]):
        copy(build/"release"/name,app_bin/("Kithrail" if APPLE and name=="kithrail-desktop" else name))
    target = f"{args.arch}-unknown-linux-musl"
    env["CARGO_TARGET_"+target.upper().replace("-","_")+"_LINKER"]="rust-lld"
    run(cargo+["-p","kithrail-guest","--target",target],cwd=src,env=env)
    guest = build/target/"release/kithrail-guest"
    check_linux_file(guest, args.arch)
    add_guest(args,guest,data,scratch,cache,env,args.arch)
    env["CARGO_TARGET_DIR"]=str(cache/"model-target")
    if args.backend=="metal" and subprocess.run(["xcrun","--find","metal"],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode!=0:
        env["MISTRALRS_METAL_PRECOMPILE"]="0"
    worker = src/"workers/inference"
    from model_build import lookup_config
    config = lookup_config(worker, scratch, env, args.offline, stock=args.stock_inference)
    run(cargo+config+["--jobs",str(args.model_jobs)]+(["--features",args.backend] if args.backend!="cpu" else []),
        cwd=worker,env=env)
    copy(cache/"model-target/release/kithrail-model",app_bin/"kithrail-model")
    if not APPLE:
        # Both programs below run locally. Refuse a stale cross-target build first.
        check_linux_file(app_bin/"kithrail-model", args.arch)
        check_linux_file(app_bin/"kithraild", args.arch)
    actual=subprocess.check_output([app_bin/"kithrail-model","--backend"],text=True,env=env).strip()
    if actual!=args.backend:raise RuntimeError("Worker backend does not match requested package")
    (data/"local-backend").write_text(actual+"\n")
    add_model(args,app_bin,data,scratch)
    notices(src,data,args.arch)
    if not args.stock_inference:
        lookup_notices(worker,data)
    if args.linux_kit:
        worker=data/"linux-worker.tar.gz"
        install_file(args.linux_kit,worker)
        worker.chmod(0o644)
        if sha(worker)!=args.linux_kit_sha256:
            raise ValueError("Linux worker kit digest mismatch")
        (data/"linux-worker.json").write_text(json.dumps({"sha256":args.linux_kit_sha256,"bytes":worker.stat().st_size})+"\n")
    if APPLE:
        apple_bundle(args,bundle,scratch)
    else:
        linux_kit(bundle,data,args,args.arch)
    return bundle


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output",type=Path,required=True,help="New installation path. Never overwrites an existing app.")
    parser.add_argument("--cache",type=Path,help="Optional reusable build cache outside the workspace")
    parser.add_argument("--offline",action="store_true",help="Use cached dependencies, appliance archives and supplied weights")
    parser.add_argument("--identity",default="-",help="macOS signing identity. Local ad hoc signature by default.")
    from devkit import layer_options, resolve_layer_options
    layer_options(parser)
    cached_tools_option(parser)
    parser.add_argument("--minimal-image",action="store_true",help="Omit the offline Rust, Python, Git, Bash and Make tool layer")
    parser.add_argument("--headless",action="store_true",help="Linux only, omit Tauri and the desktop")
    parser.add_argument("--model-jobs",type=int,default=3)
    parser.add_argument("--stock-inference",action="store_true",help="Build the unmodified upstream loaders for comparison")
    parser.add_argument("--backend",choices=["cpu","metal","cuda"],default="cpu")
    parser.add_argument("--linux-kit",type=Path,help="Include a verified Linux worker archive for local export")
    parser.add_argument("--linux-kit-sha256",help="Expected SHA-256 value from worker_kit.py")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--weights",type=Path)
    source.add_argument("--team-weights",type=Path,help="Directory of the four signed local team GGUF files. No download.")
    source.add_argument("--no-weights",action="store_true",help="Build without model weights (default)")
    source.add_argument("--include-orchestrator",action="store_true",help="Fetch and bundle the signed small orchestration model")
    args=parser.parse_args()
    try:
        args.arch = native_arch(sys.platform, platform.machine(), args.backend)
    except ValueError as error:
        parser.error(str(error))
    if APPLE and (args.headless or args.output.suffix!=".app"):
        parser.error("Apple Silicon requires a .app destination with the desktop")
    if args.offline and args.include_orchestrator:
        parser.error("Use --weights for a local file with --offline")
    if bool(args.linux_kit)!=bool(args.linux_kit_sha256):
        parser.error("Supply --linux-kit with --linux-kit-sha256")
    if args.linux_kit and (args.linux_kit.is_symlink() or not args.linux_kit.is_file() or
                           not re.fullmatch("[0-9a-f]{64}",args.linux_kit_sha256)):
        parser.error("Supply a regular Linux worker archive and SHA-256 digest")
    resolve_layer_options(parser,args,args.arch)
    if args.minimal_image and (args.display or args.cargo_layer or args.reuse_tool_image):
        parser.error("An additional layer requires the development tool image")
    if args.model_jobs < 1:
        parser.error("Positive --model-jobs required")
    dest=args.output.absolute()
    if os.path.lexists(dest):
        parser.error(f"Destination is already occupied: {dest}")
    if ROOT in dest.resolve().parents:
        parser.error("Install outside the source tree")
    with tempfile.TemporaryDirectory(prefix="kithrail-package-") as tmp:
        bundle=assemble(args,Path(tmp).resolve())
        dest.parent.mkdir(exist_ok=True,parents=True)
        try:
            dest.mkdir()
        except FileExistsError:
            parser.error("Destination created while building. Refusing to overwrite.")
        try:
            shutil.copytree(bundle,dest,dirs_exist_ok=True,symlinks=True,copy_function=install_file)
            if APPLE:
                run(["codesign","--verify","--deep","--strict",dest])
        except BaseException:
            shutil.rmtree(dest)
            raise
        print(f"Installed {dest}")


if __name__=="__main__":
    main()
