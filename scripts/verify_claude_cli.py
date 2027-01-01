#!/usr/bin/env python3
"""Check official Claude Code builds without running an account command or submitting any work."""
import argparse
import base64
import hashlib
import hmac
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile


REQUIREMENT = ('anchor apple generic and certificate leaf[subject.OU] = "Q6L2SF6YDW" '
               'and identifier "com.anthropic.claude-code"')
MIN_VERSION = (2, 1, 248)  # https://code.claude.com/docs/en/cli-reference#cli-flags
LINUX_VERSION = "2.1.345"
LINUX_NAME = "@anthropic-ai/claude-code-linux-x64-musl"
LINUX_INTEGRITY = "sha512-10sXj8FxscO6/R7ubfn40l2hsWGEJNDLdP6Kr+xXi8mjQr/fHcWtvnALCfw2xe9Hyk9CO8IxXs9WWkwawV05Lw=="
# Registry ECDSA key pinned independently from https://registry.npmjs.org/-/npm/v1/keys.
REGISTRY_KEY_ID = "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U"
REGISTRY_KEY = b"""-----BEGIN PUBLIC KEY-----
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEY6Ya7W++7aUPzvMTrezH6Ycx3c+H
OKYCcNGybJZSCJq/fd7Qa8uuAKtdIkUQtQiEKERhAmE5lMMJhP8OkDOa2g==
-----END PUBLIC KEY-----
"""
FLAGS = (
    "--print", "--restricted", "--safe-mode", "--no-chrome", "--no-session-persistence",
    "--tools", "--disable-slash-commands", "--permission-mode", "--strict-mcp-config",
    "--mcp-config", "--setting-sources", "--input-format", "--output-format", "--verbose",
    "--max-turns", "--prompt-suggestions", "--system-prompt", "--model",
)
VALUES = {
    "--tools", "--permission-mode", "--mcp-config", "--setting-sources",
    "--input-format", "--output-format", "--prompt-suggestions", "--system-prompt", "--model",
}
PROFILE = """
(version 1)
(deny default)
(import "dyld-support.sb")
(allow sysctl-read)
(allow file-read* file-map-executable
    (literal (param "CLI")) (subpath "/System/Library") (subpath "/usr/lib"))
(allow file-read* (literal "/dev/null") (literal "/dev/urandom") (literal "/dev/random"))
(allow file-read* file-write* (subpath (param "WORK")))
(allow process-exec (literal (param "CLI")))
(allow signal (target self))
"""


class CheckError(Exception):
    pass


def verify_signature(exe, env):
    result = subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "-R="+REQUIREMENT, exe],
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                            cwd=env["HOME"], env=env, timeout=30)
    if result.returncode:
        raise CheckError("Could not verify the official Claude Code signing identity")


def copy_regular(source, destination, *, executable=False):
    maximum = (768 if executable else 4) * 1024 * 1024
    with os.fdopen(os.open(source, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as src:
        info = os.fstat(src.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_mode & 0o7022
                or (executable and not info.st_mode & 0o111)
                or info.st_uid not in (0, os.geteuid()) or not 0 < info.st_size <= maximum):
            raise CheckError("Expected a trusted, regular Claude Code installation")
        destination.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        left = info.st_size
        with destination.open("xb") as dst:
            while left:
                chunk = src.read(min(1024*1024, left))
                if not chunk:
                    raise CheckError("Claude Code changed during inspection")
                dst.write(chunk)
                left -= len(chunk)
    destination.chmod(0o500 if executable else 0o400)


def copy_verified(binary, root, env):
    # The desktop CLI signature also binds its app metadata. Copy only
    # these fixed names, never any configuration from the user's profile.
    copy = root/"claude"
    if tuple(binary.parts[-3:]) == ("Contents", "MacOS", "claude"):
        bundle = root/"claude.app/Contents"
        for name in ("Info.plist", "_CodeSignature/CodeResources", "CodeResources"):
            source = binary.parents[1]/name
            if name != "CodeResources" or source.exists():
                copy_regular(source, bundle/name)
        copy = bundle/"MacOS/claude"
    copy_regular(binary, copy, executable=True)
    verify_signature(copy, env)
    return copy


def query_version(exe, env):
    result = subprocess.run([
        "/usr/bin/sandbox-exec", "-D", "CLI="+str(exe), "-D", "WORK="+env["HOME"],
        "-p", PROFILE, exe, "--version",
    ], cwd=env["HOME"], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
       stderr=subprocess.DEVNULL, timeout=30)
    if result.returncode or not 0 < len(result.stdout) <= 1024:
        raise CheckError(f"Offline version check failed (exit {result.returncode})")
    return result.stdout.decode("utf-8")


def assess(version, help_text=None):
    found = re.fullmatch(r"(\d{1,4}\.\d{1,4}\.\d{1,4})(?: \(Claude Code\))?", version.strip())
    if not found:
        raise CheckError("Expected a release version of the official Claude Code CLI")
    number = found[1]
    if tuple(map(int, number.split("."))) < MIN_VERSION:
        raise CheckError("Claude Code 2.1.248 or later is required for restricted mode")
    report = {"version": number, "account_checked": False, "generation_attempted": False}
    if help_text is None:
        return dict(report, platform="macos", signature_verified=True, advertised_flags=None)
    if number != LINUX_VERSION:
        raise CheckError("Guest CLI version differs from its package")
    options = re.findall(r"^[ \t]{1,8}(?:-[a-zA-Z],[ \t]+)?(--[\w-]+)(?=[ \t]|$)"
                         r"(?:[ ]+([<\[][^\]>\n]{1,48}[>\]]))?", help_text, re.M)
    advertised = {flag for flag, _ in options}
    missing = [f for f in FLAGS if f not in advertised]
    # The official CLI reference includes --max-turns for print mode.
    # Its 2.1.345 Linux help text omits it. Keep the bound in the adapter,
    # surface the discrepancy and never send a prompt to test its effect.
    if missing and missing != ["--max-turns"]:
        raise CheckError("Help did not advertise required options "+", ".join(missing))
    absent = VALUES - {flag for flag, value in options if value}
    if absent:
        raise CheckError("Help did not document arguments for "+", ".join(sorted(absent)))
    return dict(report, platform="linux-x86_64-musl", registry_signature_verified=True,
                advertised_flags=len(FLAGS)-len(missing), documented_only=missing,
                runtime_enforcement_checked=False)


def check(binary):
    if sys.platform != "darwin":
        raise CheckError("This verifier requires macOS signing and sandbox services")
    binary = binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="kr-claude-") as folder:
        root = Path(folder).resolve(strict=True)
        home = root/"work"
        home.mkdir(mode=0o700)
        env = {
            "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": str(home),
            "CFFIXED_USER_HOME": str(home), "TMPDIR": str(home), "NO_COLOR": "1",
            "CLAUDE_CONFIG_DIR": str(home/"config"), "DISABLE_AUTOUPDATER": "1",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        }
        copy = copy_verified(binary, root, env)
        return assess(query_version(copy, env))


def require(ok, message):
    if not ok:
        raise CheckError(message)


def verify_package(dist, tmp):
    # See https://docs.npmjs.com/about-registry-signatures/. A valid
    # signature for another version or package cannot change this pin.
    metadata = dist/"worker.json"
    require(metadata.stat().st_size <= 512*1024, "Unexpected npm metadata size")
    pkg = json.loads(metadata.read_bytes())
    require(pkg["name"] == LINUX_NAME and pkg["version"] == LINUX_VERSION
            and pkg["dist"]["integrity"] == LINUX_INTEGRITY, "Wrong Claude Code package or release")
    signatures = [s["sig"] for s in pkg["dist"]["signatures"] if s["keyid"] == REGISTRY_KEY_ID]
    # Re-publication metadata can contain multiple signatures from the same
    # pinned key. Validate every one against the same version and hash.
    require(1 <= len(signatures) <= 4, "Missing or excessive registry signatures")
    (tmp/"registry.pem").write_bytes(REGISTRY_KEY)
    for signature in signatures:
        (tmp/"registry.sig").write_bytes(base64.b64decode(signature, validate=True))
        proc = subprocess.run(["/usr/bin/openssl", "dgst", "-sha256", "-verify", "registry.pem",
                               "-signature", "registry.sig"], cwd=tmp,
                              input=f"{LINUX_NAME}@{LINUX_VERSION}:{LINUX_INTEGRITY}".encode(),
                              env={"HOME":str(tmp), "PATH":"/usr/bin:/bin"},
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
        require(proc.returncode == 0, "Invalid npm registry signature")
    with (dist/"worker.tgz").open("rb") as stream:
        require(os.fstat(stream.fileno()).st_size <= 300_000_000, "Oversized package")
        payload = stream.read(300_000_001)
    integrity = "sha512-"+base64.b64encode(hashlib.sha512(payload).digest()).decode()
    require(hmac.compare_digest(integrity, LINUX_INTEGRITY), "Linux package differs from the trusted digest")
    return payload


GUEST = b"""#!/bin/sh
set -eu
export PATH=/bin HOME=/work TMPDIR=/tmp CLAUDE_CONFIG_DIR=/work/config
export NO_COLOR=1 DISABLE_AUTOUPDATER=1 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
cd /work
ulimit -f 1024
echo KITHRAIL_CLI_VERSION
/cli --version
echo KITHRAIL_CLI_HELP
/cli --help
echo KITHRAIL_CLI_DONE
/bin/busybox poweroff -f
"""


# The opt-in probe always runs in the empty Linux guest. These strings are
# constant. A caller cannot substitute flags, a project or a user turn.
INIT_ARGS = (
    "--print", "--restricted", "--safe-mode", "--no-chrome", "--no-session-persistence",
    "--tools", "", "--disable-slash-commands", "--permission-mode", "dontAsk",
    "--strict-mcp-config", "--mcp-config", '{"mcpServers":{}}', "--setting-sources", "",
    "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
    "--max-turns", "1", "--prompt-suggestions", "false",
    "--system-prompt", "Return one JSON object. No tools.", "--model", "sonnet",
)
INIT_FRAME = '{"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}'


def init_script():
    instruction = (
        "export CLAUDE_CODE_MAX_OUTPUT_TOKENS=256 CLAUDE_CODE_DISABLE_AUTO_MEMORY=1\n"
        "export CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1 CLAUDE_CODE_DISABLE_FEEDBACK_SURVEY=1\n"
        "echo KITHRAIL_CLI_INIT\n"
        "code=0\n"
        "printf '%s\\n' " + shlex.quote(INIT_FRAME) + " | " + shlex.join(("/cli", *INIT_ARGS)) +
        ' || code=$?\necho KITHRAIL_CLI_EXIT_$code\n'
    )
    return GUEST.replace(b"echo KITHRAIL_CLI_DONE", instruction.encode()+b"echo KITHRAIL_CLI_DONE")


def init_result(lines):
    # Report only checks and counts. No command output, session or identity
    # fields from an executable are suitable for the release report.
    def unique(fields):
        require(len(fields) == len(dict(fields)), "Ambiguous guest response")
        return dict(fields)

    frames = lines.splitlines()
    require(0 < len(frames) <= 16 and len(lines) <= 256*1024, "Unexpected initialization length")
    try:
        decoded = [json.loads(line, object_pairs_hook=unique) for line in frames]
    except (ValueError, RecursionError):
        raise CheckError("Invalid initialization response") from None
    require(all(isinstance(frame, dict) for frame in decoded) and
            all(frame.get("type") in ("system", "rate_limit_event") for frame in decoded[:-1]) and
            decoded[-1].get("type") == "control_response", "Unexpected initialization event")
    reply = decoded[-1].get("response")
    require(isinstance(reply, dict) and reply.get("request_id") == "init" and
            reply.get("subtype") == "success", "Guest CLI declined initialization")
    data = reply.get("response")
    require(isinstance(data, dict) and data.get("current_permission_mode") == "dontAsk" and
            data.get("fast_mode_state") == "off" and data.get("remote_control_auto_enable") is False
            and data.get("remote_control_auto_connect_default") is False, "Unexpected CLI permissions")
    account = data.get("account") or {}
    require(isinstance(account, dict) and not any(account.get(k) for k in
            ("email", "emailAddress", "subscriptionType", "organizationId")), "Expected an empty profile")
    models = data.get("models")
    require(isinstance(models, list) and 0 < len(models) <= 128 and
            all(isinstance(m, dict) and all(isinstance(m.get(k),str) and 0 < len(m[k]) <= 256
                    for k in ("value", "resolvedModel")) for m in models),
            "No compatible offline model descriptors")
    return {"initialized": True, "startup_flags": len(FLAGS), "model_descriptors": len(models),
            "remote_control_disabled": True, "user_turns": 0}


def boot_files(tmp, cache, payload, initialize=False):
    import io
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from build_guest import Cpio, SUMS, VERSION, sha

    for filename, checksum in zip((f"alpine-virt-{VERSION}-x86_64.iso",
                                  f"alpine-minirootfs-{VERSION}-x86_64.tar.gz"), SUMS["x86_64"]):
        source = cache/filename
        require(source.stat().st_size <= 128*1024**2, "Oversized Linux image")
        data = source.read_bytes()
        require(sha(data) == checksum, "Expected the project-pinned Alpine boot files")
        (tmp/filename).write_bytes(data)
    kernel = subprocess.check_output([shutil.which("bsdtar") or "tar", "-xOf",
                                      tmp/f"alpine-virt-{VERSION}-x86_64.iso", "boot/vmlinuz-virt"],
                                     cwd=tmp, env={"HOME":str(tmp), "PATH":"/usr/bin:/bin"}, timeout=20)
    (tmp/"kernel").write_bytes(kernel)
    init = Cpio()
    exe = stat.S_IFREG | 0o755
    for directory in ("dev", "bin", "lib", "etc", "proc", "sys", "tmp", "work"):
        init.write(directory, mode=stat.S_IFDIR|0o755)
    init.write("dev/console", mode=stat.S_IFCHR|0o600, device=(5, 1))
    init.write("dev/null", mode=stat.S_IFCHR|0o666, device=(1, 3))
    init.write("etc/passwd", b"root:x:0:0:guest:/work:/bin/sh\n")
    init.write("etc/group", b"root:x:0:\n")
    with tarfile.open(tmp/f"alpine-minirootfs-{VERSION}-x86_64.tar.gz") as tar:
        for member in tar:
            name = member.name.removeprefix("./")
            if name in ("bin/busybox", "lib/ld-musl-x86_64.so.1") and member.isfile():
                init.write(name, tar.extractfile(member).read(), exe)
    for name in ("sh", "mount"):
        init.write("bin/"+name, b"busybox", stat.S_IFLNK|0o777)
    init.write("init", init_script() if initialize else GUEST, exe)
    with tarfile.open(fileobj=io.BytesIO(payload), mode="r|gz") as tar:
        for member in tar:
            if member.name == "package/claude":
                require(member.isfile() and 0 < member.size < 300_000_000, "Expected the Linux CLI binary")
                elf = tar.extractfile(member).read()
                require(elf[:6] == b"\x7fELF\x02\x01" and elf[18:20] == b"\x3e\0", "Wrong CLI architecture")
                init.write("cli", elf, exe)
                break
        else:
            raise CheckError("Missing guest CLI")
    init.write("TRAILER!!!", mode=0)
    with (tmp/"boot.cpio").open("xb") as out:
        out.write(init.buf.getbuffer())
        out.write(bytes(-out.tell()%512))


def guest_output(tmp):
    command = [
        shutil.which("qemu-system-x86_64") or "qemu-system-x86_64", "-machine",
        "microvm,acpi=on,auto-kernel-cmdline=on", "-accel", "tcg", "-cpu", "max", "-smp", "1",
        "-m", "1408", "-no-reboot", "-display", "none", "-nodefaults", "-nic", "none",
        "-monitor", "none", "-serial", "stdio", "-kernel", "kernel", "-initrd", "boot.cpio",
        "-append", "console=ttyS0 quiet panic=1 random.trust_cpu=on pci=off rdinit=/init",
    ]
    result = subprocess.run(command, cwd=tmp, env={"HOME":str(tmp), "PATH":"/usr/bin:/bin"},
                            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, timeout=180)
    require(result.returncode == 0 and len(result.stdout) <= 1024*1024, "Linux CLI guest failed")
    return result.stdout.decode("utf-8").replace("\r", "")


def assess_guest(console, initialize=False):
    version, _, rest = console.partition("KITHRAIL_CLI_VERSION\n")[2].partition("KITHRAIL_CLI_HELP\n")
    help_text, done, _ = rest.partition("KITHRAIL_CLI_DONE\n")
    require(done, "Linux CLI guest did not finish both checks")
    summary = {}
    if initialize:
        help_text, start, logs = help_text.partition("KITHRAIL_CLI_INIT\n")
        rows, _, code = logs.partition("KITHRAIL_CLI_EXIT_")
        require(start and code == "0\n", "Linux initialization did not finish successfully")
        summary = init_result(rows)
    return dict(assess(version, help_text), **summary)


def check_linux(dist, cache, initialize=False):
    with tempfile.TemporaryDirectory(prefix="kr-cli-vm-") as folder:
        tmp = Path(folder).resolve(strict=True)
        boot_files(tmp, cache, verify_package(dist, tmp), initialize)
        return assess_guest(guest_output(tmp), initialize)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--desktop", action="store_true", help="Inspect the bundled macOS CLI")
    group.add_argument("--binary", type=Path, help="Absolute path to an official Claude Code executable")
    group.add_argument("--linux", type=Path, help="Private directory with worker.json and worker.tgz")
    parser.add_argument("--alpine-cache", type=Path, help="Directory with pinned x86 Linux boot files")
    parser.add_argument("--initialize", action="store_true",
                        help="Also check startup flags in the offline Linux VM with zero user turns")
    args = parser.parse_args()
    if args.initialize and not args.linux:
        parser.error("--initialize is only available in the isolated Linux guest")
    if bool(args.linux) != bool(args.alpine_cache):
        parser.error("Use --linux and --alpine-cache together")
    if args.binary and not args.binary.is_absolute():
        parser.error("Use an absolute executable path")
    try:
        if args.linux:
            print(json.dumps(check_linux(args.linux, args.alpine_cache, args.initialize), sort_keys=True))
            return
        binary = args.binary or (
            Path.home()/"Library/Application Support/Claude/claude-code-fixed/a/claude.app/Contents/MacOS/claude")
        print(json.dumps(check(binary), sort_keys=True))
    except CheckError as error:
        parser.error(str(error))
    except (OSError, ValueError, KeyError, TypeError, tarfile.TarError, subprocess.SubprocessError):
        parser.error("Offline Claude Code check failed. Confirm the installation and sandbox availability.")


if __name__ == "__main__":
    main()
