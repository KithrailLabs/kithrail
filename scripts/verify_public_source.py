#!/usr/bin/env python3
"""Offline preflight for a clean Kithrail source repository.

Inspects Git objects directly, including removed files in reachable history.
No checkout, network request, history rewrite, push or visibility change.
Inputs for --private-terms are one literal per line and are never printed.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import tempfile


# Historical icons must still pass the full-history check. Each digest is
# restricted to its reviewed path. Check artwork and metadata before adding.
ARTWORK = {
    "desktop/src-tauri/icons/icon.ico": {
        "66efd91467c90f73cdeeb53b1c512d8c355b202d88dc5801c3a8fc35273409b4",
        "fb5ac76ce469ef8425f99281171c0aa15b89da033ff1cd752ca8418a3b8f7cc1",
    },
    "desktop/src-tauri/icons/icon.png": {
        "3b9bc90982f0b08bdd747b6c39c44321086b669e48799972e8666e90b7d0579a",
        "f4f5d5a6a2dce9946da10987339d1e271b30a1754e4da10e2997fa1eef3298d2",
    },
    "desktop/src/favicon.ico": {"695a0492cfa3443068e6f97f235226ba3d69f593f8edec44112ea6efcc4b908d"},
    "docs/images/kithrail-network.png": {"89dc6f06b7e0e506f93c6becd48332b468b24b07ed302abf8f17865e54b6371a"},
}
BLOCKED_DIRS = {".git", "node_modules", "target", ".ssh", ".aws", ".gnupg", "profiles", "claude-code-login",
                "codex-login", "introductions",
                "keychain", ".kithrail", "__pycache__", "backups", ".kube", ".docker", "secrets"}
BLOCKED_SUFFIXES = {".log", ".sock", ".patch", ".db", ".key", ".pem", ".p12", ".pfx", ".seed",
                    ".keychain", ".gguf", ".safetensors", ".ext4", ".raw", ".img", ".bundle",
                    ".backup", ".dmg", ".sqlite", ".sqlite3", ".kithrail-db", ".zip", ".tar", ".gz",
                    ".tgz", ".zst", ".bin", ".onnx", ".ggml", ".qcow2", ".secrets", ".recovery",
                    ".age", ".mobileprovision", ".keystore", ".keychain-db", ".profdata", ".profraw",
                    ".jks", ".kdbx", ".recovery-key", ".receipt"}
BLOCKED_NAMES = {".ds_store", "tools.lock", "pilot.json", "game-preview.json", "linux-worker.json",
                 ".claude.json",
                 ".netrc", ".npmrc", ".pypirc", ".git-credentials", "credentials", "credentials.toml",
                 "secrets.json", "secrets.toml", "auth.json"}
BLOCKED_ENDINGS = (".preview.json", ".private.json", ".private.toml", ".local.json", ".receipt.json",
                   "credentials.json", ".db-journal", ".db-shm", ".db-wal")
SENSITIVE_PATH = re.compile(rb"(?i)(?:/(?:Users|home|Volumes)/[^/\s]+/|[a-z]:\\users\\[^\\]+\\|/private[/]tmp/[^/\s]+/)")
PERSONAL_EMAIL = re.compile(rb"(?i)\b[\w.+-]+@(?:gmail|icloud|hotmail|outlook|yahoo|protonmail)\.[a-z]+\b")
GITHUB_AUTHOR = re.compile(rb"[^\s<>]+@(?:users\.noreply\.github\.com|noreply\.github\.com)\Z", re.I)
ADDRESS = re.compile(rb"(?i)[\w.+-]+@[\w-]+(?:\.[\w-]+)+")


def require(value, issue):
    if not value:
        raise ValueError(issue)


def check_text(data, terms):
    lower = data.lower()
    require(not any(term in lower for term in terms), "private term")
    require(not SENSITIVE_PATH.search(data), "machine-specific path")
    require(not PERSONAL_EMAIL.search(data), "personal email")


def check_file(name, mode, data, terms):
    path = PurePosixPath(name)
    leaf = path.name.lower()
    require(mode in (b"100644", b"100755"), "symlink or submodule")
    require(not path.is_absolute() and ".." not in path.parts and "\\" not in name and
            all(c.isprintable() for c in name), "unsafe source path")
    require(not BLOCKED_DIRS.intersection(part.lower() for part in path.parts)
            and not any(part.lower().startswith(".kithrail-") or part.lower().endswith(".app")
                        for part in path.parts)
            and path.suffix.lower() not in BLOCKED_SUFFIXES
            and leaf not in BLOCKED_NAMES
            and not leaf.startswith((".env", "id_ed25519", "id_rsa", "id_ecdsa", "id_dsa", "config.local.", ".claude.json.backup"))
            and not leaf.endswith(BLOCKED_ENDINGS)
            and not any(marker in leaf for marker in (".sqlite", ".gguf.", ".backup-")),
            "local or generated file")
    check_text(name.encode(), terms)
    check_text(data, terms)
    if name in ARTWORK or b"\0" in data:
        require(hashlib.sha256(data).hexdigest() in ARTWORK.get(name, ()), "unreviewed binary")
    else:
        data.decode("utf-8")
    if name.startswith("examples/") and name.endswith(".json"):
        item = json.loads(data)
        if isinstance(item, dict) and "repos" in item:
            require(item.get("publish") is False and item.get("allowed_providers") == ["local"],
                    "example grants publication or a hosted service")
            for repo in item["repos"]:
                require(repo["revision"] == "0"*40 and
                        repo["remote"] in ("KithrailLabs/kithrail", "local/"+repo["name"]),
                        "project-specific commit or remote")
            require(item.get("toolchains", {}).get("studio", "0"*40) == "0"*40, "project-specific tool pin")


def scan(repository, terms=(), inspect=None, *, expected_root=None):
    root = Path(repository).resolve(strict=True)
    git = shutil.which("git")
    require(git, "Git is required")
    env = dict(PATH=os.environ["PATH"], GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
               GIT_NO_REPLACE_OBJECTS="1", GIT_OPTIONAL_LOCKS="0", GIT_NO_LAZY_FETCH="1",
               GIT_TERMINAL_PROMPT="0", GIT_ALLOW_PROTOCOL="")
    def read(*args):
        return subprocess.check_output([git, "--no-pager", "-c", "core.hooksPath=/dev/null",
            "-c", "core.fsmonitor=false", *args], cwd=root, env=env, timeout=90,
            stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def metadata(data):
        check_text(data, terms)
        # Commit trailers, tag messages and even ref names can contain a
        # personal address outside the author, committer or tagger header.
        require(all(GITHUB_AUTHOR.fullmatch(address) for address in ADDRESS.findall(data)),
                "Git author or metadata address needs privacy review")
        if inspect:
            inspect(data)

    require(read("rev-parse", "--is-shallow-repository").strip() == b"false", "full history required")
    grafts = root / os.fsdecode(read("rev-parse", "--git-path", "info/grafts").rstrip(b"\n"))
    require(not grafts.exists(), "full history without Git grafts required")
    refs = read("for-each-ref", "--format=%(refname) %(objecttype)").splitlines()
    require(refs, "empty repository")
    for ref in refs:
        metadata(ref)
        require(ref.startswith((b"refs/heads/", b"refs/remotes/", b"refs/tags/")),
                "review extra refs separately")
        name, kind = ref.rsplit(b" ", 1)
        if kind == b"tag":
            body = read("cat-file", "tag", name.decode())
            metadata(body)
            require(b"\ntype commit\n" in body, "tag must name a commit")
            tagger = re.search(rb"(?m)^tagger [^\n]*<([^<>]+)> ", body)
            require(tagger and GITHUB_AUTHOR.fullmatch(tagger[1]), "tag author needs privacy review")
        else:
            require(kind == b"commit", "non-commit reference")
    if expected_root is not None:
        require(re.fullmatch(r"[0-9a-f]{40}", expected_root), "expected a full root commit ID")
        roots = read("rev-list", "--max-parents=0", "--all", "HEAD").decode().splitlines()
        require(roots == [expected_root], "unexpected or unrelated Git history")
    commits = read("rev-list", "--all", "HEAD").decode().splitlines()
    checked = set()
    for revision in commits:
        message = read("cat-file", "commit", revision)
        metadata(message)
        people = re.findall(rb"(?m)^(?:author|committer) [^\n]*<([^<>]+)> ", message.split(b"\n\n", 1)[0])
        require(len(people) == 2 and all(GITHUB_AUTHOR.fullmatch(p) for p in people),
                "commit author or committer needs privacy review")
        entries = read("ls-tree", "-rz", "--full-tree", revision).split(b"\0")
        for entry in filter(None, entries):
            if entry in checked:
                continue
            meta, filename = entry.split(b"\t", 1)
            mode, kind, oid = meta.split()
            require(kind == b"blob", "non-file source entry")
            require(int(read("cat-file", "-s", oid.decode())) <= 2*1024*1024,
                    "oversize file needs manual review")
            try:
                name = filename.decode()
                data = read("cat-file", "blob", oid.decode())
                check_file(name, mode, data, terms)
            except (ValueError, UnicodeError, KeyError, TypeError) as error:
                reason = str(error) if type(error) is ValueError else "malformed input"
                raise ValueError(f"{revision[:10]} blob {oid[:10]} needs review ({reason})") from None
            # The detector can flush a previous batch while adding this
            # filename. Only per-file errors above identify a specific blob.
            if inspect:
                inspect(filename)
                if name not in ARTWORK:
                    inspect(data)
            checked.add(entry)
    return {"commits": len(commits), "versions": len(checked), "refs": len(refs)}


def verify(repository, terms=(), *, expected_root=None):
    binary = shutil.which("gitleaks")
    require(binary, "Install Gitleaks to run the credential check")
    # Ignore repository-supplied exceptions and log no source content.
    with tempfile.TemporaryDirectory(prefix="kr-scan-") as folder:
        settings = Path(folder)/"rules.toml"
        settings.write_text("[extend]\nuseDefault = true\n")
        ignore = Path(folder)/"empty"
        ignore.touch()
        env = {k: v for k, v in os.environ.items() if k in ("PATH", "TMPDIR", "SystemRoot")}
        env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_NO_REPLACE_OBJECTS="1",
                   GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0", GIT_ALLOW_PROTOCOL="")
        def detect(command, *args, data=b""):
            result = subprocess.run([binary, command, "--no-banner", "--redact", "--no-color",
                "--gitleaks-ignore-path", str(ignore), "--ignore-gitleaks-allow",
                "--config", str(settings), *args], cwd=folder, env=env, input=data,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=240)
            require(result.returncode == 0,
                    "Gitleaks failed or found possible credentials. Inspect locally with redaction.")

        # Git diffs alone can miss metadata, binary-marked text and content
        # introduced at merge time. Also check complete text objects with no
        # path exclusions. Keep them in memory and never log or save a match.
        pending = bytearray()

        def flush():
            if pending:
                detect("stdin", data=bytes(pending))
                pending.clear()

        def inspect(data):
            if len(pending) + len(data) > 1024 * 1024:
                flush()
            pending.extend(data)
            pending.extend(b"\n")

        result = scan(repository, terms, inspect, expected_root=expected_root)
        flush()
        detect("git", "--log-opts=--all HEAD --no-ext-diff --no-textconv -m", str(Path(repository).resolve()))
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository", nargs="?", type=Path, default=Path.cwd())
    parser.add_argument("--private-terms", type=Path, help="Private checklist outside the repository")
    parser.add_argument("--expected-root", help="Require one known root commit across HEAD and all refs")
    args = parser.parse_args()
    try:
        repo = args.repository.resolve(strict=True)
        terms = set()
        if args.private_terms:
            path = args.private_terms.resolve(strict=True)
            require(not path.is_relative_to(repo), "keep the checklist outside the repository")
            terms = {s.strip().lower() for s in path.read_bytes().splitlines() if s.strip()}
            require(terms, "empty private checklist")
        result = verify(repo, terms, expected_root=args.expected_root)
        print(json.dumps(dict(**result, private_terms=len(terms), credential_scan="passed")))
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.error(str(error) if type(error) is ValueError else "source verification could not finish")


if __name__ == "__main__":
    main()
