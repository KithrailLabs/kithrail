"""Disposable local Git and binary fixtures for the Core worker trials."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def git(path, *args):
    return subprocess.check_output(
        ["/usr/bin/git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
         "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgSign=false", *args],
        cwd=path, env={"PATH":"/usr/bin:/bin", "HOME":str(path), "TMPDIR":tempfile.gettempdir(),
                       "GIT_CONFIG_NOSYSTEM":"1", "GIT_CONFIG_GLOBAL":"/dev/null"}, text=True).strip()


def code_fixture(root, spec, multi, nested=False):
    repo = root/"demo"
    repo.mkdir()
    git(repo, "init", "-b", "main", "-q")
    prefix = "src/" if nested else ""
    if nested:
        (repo/"src").mkdir()
        (repo/"src/night_route.sh").write_text("echo uptown\n")
        (repo/"AGENTS.md").write_text(
            "Keep the shell script and the station sign as separate one-line files. Preserve unrelated services.\n")
    (repo/prefix/"route.sh").write_text("echo uptown\n")
    files = [prefix+"route.sh"]
    if multi:
        (repo/prefix/"sign.txt").write_text("uptown\n")
        files.append(prefix+"sign.txt")
    inputs = ["src", "AGENTS.md"] if nested else files
    git(repo, "add", *inputs)
    git(repo, "commit", "-qm", "Base")
    check = '[ "$(sh route.sh)" = downtown ] || { echo expected downtown >&2; exit 1; }'
    title = "In repository demo, change route.sh to print downtown instead of uptown. Preserve the shell script format."
    if multi:
        title = ("In repository demo, change route.sh to print downtown and sign.txt to contain downtown. "
                 "Replace uptown in both files. Keep the shell command in route.sh and plain text in sign.txt.")
        check += '; [ "$(cat sign.txt)" = downtown ] || { echo check sign.txt >&2; exit 2; }'
    if nested:
        check = "cd src; " + check + '; [ "$(sh night_route.sh)" = uptown ]'
    spec.update(repos=[dict(name="demo", remote="fixture/demo", branch="main",
                           revision=git(repo, "rev-parse", "HEAD"), inputs=inputs,
                           writable=["src"] if nested else files)],
                checks=[dict(name="destination", repo="demo", argv=["/bin/sh", "-ec", check])])
    return repo, files, title


def stage(args, root):
    apple = sys.platform == "darwin"
    exe = root/("Contents/MacOS" if apple else "bin")
    exe.mkdir(parents=True)
    programs = {"kithraild":args.daemon, "kithrail-vm":args.vm, "kithrail-model":args.worker}
    for name, source in programs.items():
        shutil.copy2(source, exe/name)
    resources = root/("Contents/Resources/kithrail" if apple else "share/kithrail")
    resources.mkdir(parents=True)
    if getattr(args, "gpu", False):
        backend = subprocess.check_output([exe/"kithrail-model", "--backend"], text=True).strip()
        if backend not in ("cuda", "metal"):
            raise ValueError("GPU exercise requires an accelerated build")
        (resources/"local-backend").write_text(backend+"\n")
    if apple:
        (resources/"image").symlink_to(args.image.resolve(strict=True))
    elif args.image.resolve(strict=True) != Path("/var/lib/kithrail/image"):
        raise ValueError("Use the installed Linux service image at /var/lib/kithrail/image")
    (resources/"models").symlink_to(args.weights.resolve())
    return exe
