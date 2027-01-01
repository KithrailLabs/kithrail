"""The public-source preflight must catch sensitive material even after deletion."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from verify_public_source import check_file, scan, verify


def repository(root):
    def git(*args, data=None):
        return subprocess.check_output(["git", "-c", "core.hooksPath=/dev/null",
            "-c", "user.name=Test", "-c", "user.email=fixture@users.noreply.github.com",
            "-c", "commit.gpgSign=false", "-c", "tag.gpgSign=false", *args], cwd=root,
            input=data, env={"PATH": os.environ["PATH"], "GIT_CONFIG_GLOBAL": os.devnull,
                             "GIT_CONFIG_NOSYSTEM": "1", "HOME": str(root)})
    git("init", "-q", "--template=", "-b", "main")
    return git


class PublicSource(unittest.TestCase):
    def test_packaged_icons_are_reviewed_by_path_and_exact_bytes(self):
        root = Path(__file__).resolve().parents[1]
        for name in ("desktop/src-tauri/icons/icon.png", "desktop/src-tauri/icons/icon.ico",
                     "desktop/src/favicon.ico"):
            with self.subTest(name=name):
                icon = (root / name).read_bytes()
                check_file(name, b"100644", icon, ())
                with self.assertRaisesRegex(ValueError, "unreviewed binary"):
                    check_file(name, b"100644", icon + b"extra", ())
                with self.assertRaisesRegex(ValueError, "unreviewed binary"):
                    check_file("other/icon.ico", b"100644", icon, ())

    def test_risky_files_and_machine_paths_require_review(self):
        cases = [
            ("fresh/key.pem", b"100644", b"secret"),
            ("link", b"120000", b"../directory"),
            ("picture.png", b"100644", b"\x89PNG\0"),
            ("record.txt", b"100644", b"/"+"Users".encode()+b"/example/Desktop/project"),
            ("game-preview.json", b"100644", b"{}"),
            ("example.local.json", b"100644", b"{}"),
            ("todo.md", b"100644", b"person@"+b"gmail.com"),
            ("examples/note.json", b"100644", b'{"allowed_providers":["local"],"publish":false,'
                b'"repos":[{"name":"x","remote":"local/x","revision":"abc"}]}'),
        ]
        for name, mode, payload in cases:
            with self.subTest(name=name), self.assertRaises(ValueError):
                check_file(name, mode, payload, ())
        check_file("docs/readme.md", b"100644", b"Share only reviewed source.", ())
        for name in ["Keys/ID_ECDSA", ".git-credentials", ".NETRC", ".npmrc", "credentials.toml",
                     "node/Claude-Code-Login/settings.json", ".claude.json", ".claude.json.backup.42",
                     "node/Codex-Login/session", "node/Introductions/pending.hold",
                     "profile.sqlite3-wal", "profile.db-journal", "secrets.json", "auth.json", "wallet.kdbx", "private.backup-4", ".kube/config",
                     "mac/Kithrail.app/Contents/Info.plist", "work.PRIVATE.toml", "linux-worker.json",
                     "private/work.receipt", "work.RECEIPT.json",
                     ".kithrail-cache/notes", "model.gguf.part", "provider.Credentials.json"]:
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "local or generated"):
                check_file(name, b"100644", b"sample", ())

    def test_history_scan_catches_deleted_text_and_redacts_it(self):
        with tempfile.TemporaryDirectory(prefix="kr-git-") as folder:
            root = Path(folder)
            git = repository(root)
            file=root/"index.txt"
            file.write_text("Internal project label")
            git("add", "index.txt")
            git("commit", "-qm", "Example")
            file.write_text("Ready")
            git("commit", "-qam", "Revised")
            self.assertEqual(scan(root)["commits"], 2)
            with self.assertRaises(ValueError) as failure:
                scan(root, [b"internal project label"])
            self.assertNotIn("internal project label", str(failure.exception).lower())
            self.assertIn("private term", str(failure.exception))
            git("-c", "user.email=fixture@example.invalid", "commit", "--allow-empty", "-qm", "Personal")
            with self.assertRaisesRegex(ValueError, "author"):
                scan(root)

    def test_pinned_history_rejects_an_unrelated_ref(self):
        with tempfile.TemporaryDirectory(prefix="kr-git-") as folder:
            root = Path(folder)
            git = repository(root)
            git("commit", "--allow-empty", "-qm", "Initial")
            expected = git("rev-parse", "HEAD").decode().strip()
            git("commit", "--allow-empty", "-qm", "Second")
            self.assertEqual(scan(root, expected_root=expected)["commits"], 2)
            for wrong in (expected[:9], "0" * 40):
                with self.assertRaises(ValueError):
                    scan(root, expected_root=wrong)
            tree = git("write-tree").decode().strip()
            other = git("commit-tree", tree, "-m", "Unrelated").decode().strip()
            git("tag", "other", other)
            with self.assertRaisesRegex(ValueError, "unrelated Git history"):
                scan(root, expected_root=expected)

    def test_git_metadata_addresses_and_hidden_history(self):
        with tempfile.TemporaryDirectory(prefix="kr-git-") as folder:
            root = Path(folder)
            git = repository(root)
            git("commit", "--allow-empty", "-qm", "Example")
            grafts = root / ".git/info/grafts"
            grafts.parent.mkdir(exist_ok=True)
            grafts.write_bytes(git("rev-parse", "HEAD"))
            with self.assertRaisesRegex(ValueError, "grafts"):
                scan(root)
            grafts.unlink()
            git("commit", "--allow-empty", "-qm", "Change\n\nCo-authored-by: Example <a@example.invalid>")
            with self.assertRaisesRegex(ValueError, "metadata address") as failure:
                scan(root)
            self.assertNotIn("example.invalid", str(failure.exception))

    def test_a_batch_failure_does_not_misidentify_the_next_file(self):
        with tempfile.TemporaryDirectory(prefix="kr-git-") as folder:
            root = Path(folder)
            git = repository(root)
            for name in ("first.txt", "second.txt"):
                (root / name).write_text("sample")
            git("add", "first.txt", "second.txt")
            git("commit", "-qm", "Test batch")

            def inspect(data):
                if data == b"second.txt":
                    raise ValueError("Gitleaks rejected a previous batch")

            with self.assertRaisesRegex(ValueError, "^Gitleaks rejected a previous batch$"):
                scan(root, inspect=inspect)

    @unittest.skipUnless(shutil.which("gitleaks"), "requires Gitleaks")
    def test_credentials_outside_ordinary_patch_lines_are_rejected(self):
        # Synthetic pattern, assembled only inside the disposable fixture.
        sample = b"gh" + b"p_" + b"0FictionalExampleOnly0000000000ABC22"
        for kind in ("message", "tag", "binary-marked text", "merge", "ref"):
            with self.subTest(kind=kind), tempfile.TemporaryDirectory(prefix="kr-git-") as folder:
                root = Path(folder)
                git = repository(root)
                git("commit", "--allow-empty", "-qm", "Safe")
                self.assertEqual(verify(root)["commits"], 1)
                if kind == "message":
                    git("commit", "--allow-empty", "-q", "-F", "-", data=b"Subject\n\n" + sample + b"\n")
                elif kind == "tag":
                    git("tag", "-a", "trial", "-F", "-", data=sample + b"\n")
                elif kind == "ref":
                    git("branch", sample.decode())
                elif kind == "binary-marked text":
                    (root / ".gitattributes").write_text("example.txt binary\n")
                    (root / "example.txt").write_bytes(sample + b" # gitleaks:allow\n")
                    git("add", ".gitattributes", "example.txt")
                    git("commit", "-qm", "Example")
                    git("rm", "-q", "example.txt")
                    git("commit", "-qm", "Gone")
                else:
                    git("checkout", "-qb", "side")
                    git("commit", "--allow-empty", "-qm", "Side")
                    git("checkout", "-q", "main")
                    git("commit", "--allow-empty", "-qm", "Other")
                    (root / "note").write_bytes(sample + b"\n")
                    git("add", "note")
                    tree = git("write-tree").decode().strip()
                    commit = git("commit-tree", tree, "-m", "Merge", "-p", "main", "-p", "side")
                    git("branch", "trial", commit.decode().strip())
                with self.assertRaisesRegex(ValueError, "Gitleaks") as failure:
                    verify(root)
                self.assertNotIn(sample.decode(), str(failure.exception))
