"""Exercise the offline Rust notice collector with disposable lockfiles and archives."""
from hashlib import sha256
from io import BytesIO
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import rust_notices

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
INDEX = "index.crates.io-1949cf8c6b5b557f"


def entry(name, data=b"missing"):
    return (f'[[package]]\nname = "{name}"\nversion = "1.0.0"\nsource = "{REGISTRY}"\n'
            f'checksum = "{sha256(data).hexdigest()}"\n')


class RustNotices(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name).resolve()
        self.src, self.home, self.extra = root/"source", root/"cargo", root/"extra"
        self.cache = self.home/"registry/cache"/INDEX
        for directory in (self.cache, self.extra, self.src/"workers/inference"):
            directory.mkdir(parents=True)

    def locks(self, runtime, worker=""):
        local = 'version = 4\n[[package]]\nname = "kithrail-local"\nversion = "1.0.0"\n'
        for path, rows in (("Cargo.lock", runtime), ("workers/inference/Cargo.lock", worker)):
            (self.src/path).write_text(local + rows, encoding="utf-8")

    def crate(self, name, files, *, extra=False):
        data = BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as archive:
            for path, content in files:
                item = tarfile.TarInfo(f"{name}-1.0.0/{path}")
                if content is None:
                    item.type, item.linkname = tarfile.SYMTYPE, "README"
                else:
                    item.size = len(content)
                archive.addfile(item, BytesIO(content) if content is not None else None)
        folder = self.extra if extra else self.cache
        (folder/f"{name}-1.0.0.crate").write_bytes(data.getvalue())
        return entry(name, data.getvalue())

    def collect(self, **options):
        return rust_notices.collect(self.src, self.home, **options)

    def test_sorted_deduplicated_bytes_across_both_locks_and_caches(self):
        z = self.crate("z", [("NOTICE", b"shared\n")], extra=True)
        files = [("LICENSE", b"shared\n"), ("COPYING", b"different")]
        a = self.crate("a", files)
        self.locks(z + a, a)
        text, report = self.collect(extra_cache=self.extra, require_all=True)
        self.assertEqual(text, b"\na-1.0.0 COPYING\n\ndifferent\n\na-1.0.0 LICENSE\n"
                               b"z-1.0.0 NOTICE\n\nshared\n\n")
        self.assertEqual(report["sha256"], sha256(text).hexdigest())
        self.assertEqual(report["unique_texts"], 2)
        self.assertEqual([report[k] for k in ("packages", "archives", "notices")], [2, 2, 3])
        self.locks(self.crate("a", reversed(files)), z)
        # Reordering tar members changes the archive pin but cannot change
        # which notice bytes and package labels are printed.
        reordered, other = self.collect(extra_cache=self.extra)
        self.assertEqual(reordered, text)
        self.assertNotEqual(report.pop("archives_sha256"), other.pop("archives_sha256"))
        self.assertEqual(other, report)

    def test_include_only_recognized_notice_paths(self):
        selected = ["lIcEnCe-MIT", "LICENSES", "COPYRIGHTS.txt", "COPYRIGHT", "COPYING.LIB",
                    "NOTICES+BSD", "unlicense", "LiCeNcEs/MIT.txt", "LICENSE/Apache-2.0.TXT"]
        ignored = ["Licensee.txt", "NOTICEBOARD", "LICENSE.rs", "NOTICE.PY", "COPYING.toml", "AUTHORS",
                   "src/LICENSE", "LICENSES/sub/MIT.txt", "LICENSES/MIT.md", "docs/NOTICE"]
        self.locks(self.crate("demo", [(p, b"text") for p in selected] +
                              [(p, b"ignore") for p in ignored]))
        text, report = self.collect()
        self.assertEqual(report["notices"], len(selected))
        self.assertEqual(text, ("\n" + "\n".join("demo-1.0.0 " + p for p in sorted(selected))
                                + "\n\ntext\n").encode())

    def test_package_specific_whole_notice_and_comment_prefix(self):
        whole = b"Copyright and terms\r\n"
        header = b"// Terms with a link\n"
        spec = {"whole-1.0.0": {"AUTHORS": (None, sha256(whole).hexdigest())},
                "prefix-1.0.0": {"src/lib.rs": (len(header), sha256(header).hexdigest())}}
        with patch.dict(rust_notices.SPECIAL_FILES, spec):
            self.locks(self.crate("whole", [("AUTHORS", whole)]),
                       self.crate("prefix", [("src/lib.rs", header + b"fn ignored() {}\n")]))
            text, report = self.collect(require_all=True)
            self.assertEqual(text, b"\nprefix-1.0.0 HEADER-src_lib.rs\n\n" + header +
                             b"\n\nwhole-1.0.0 AUTHORS\n\n" + whole + b"\n")
            self.assertEqual(report["without_notice"], ["prefix-1.0.0"])

    def test_reviewed_notice_is_required_even_if_archive_is_relocked(self):
        body = b"Reviewed text\n"
        for name, length in (("AUTHORS", None), ("lib.rs", len(body))):
            spec = {"sample-1.0.0": {name: (length, sha256(body).hexdigest())}}
            for files in ([], [(name, None)], [(name, b"x")], [(name, b"X" + body[1:])],
                          [(name, body), (name, body)], [("else/" + name, body)]):
                with self.subTest(name=name, files=files), patch.dict(rust_notices.SPECIAL_FILES, spec):
                    self.locks(self.crate("sample", files))
                    with self.assertRaises(ValueError):
                        self.collect()
        # The whole AUTHORS file is checked, including its last line.
        with patch.dict(rust_notices.SPECIAL_FILES,
                        {"sample-1.0.0": {"AUTHORS": (None, sha256(body).hexdigest())}}):
            self.locks(self.crate("sample", [("AUTHORS", body + b"extra")]))
            with self.assertRaises(ValueError):
                self.collect()

    def test_stale_files_and_unpacked_registry_cannot_supply_missing_notices(self):
        unpacked = self.home/"registry/src"/INDEX/"absent-1.0.0/LICENSE"
        unpacked.parent.mkdir(parents=True)
        unpacked.write_bytes(b"unpacked")
        (self.cache/"absent-1.0.1.crate").write_bytes(b"stale")
        (self.cache/"absent-1.0.0.crate.old").write_bytes(b"stale")
        silent = self.crate("silent", [("README.md", b"readme")])
        other = self.crate("other", [("examples/LICENSE", b"unrelated")])
        self.locks(silent, other)
        self.assertEqual(self.collect(require_all=True)[0], b"")
        self.locks(entry("z") + silent, entry("absent") + silent + other)
        _, report = self.collect()
        self.assertEqual([report[k] for k in ("packages", "archives", "notices")], [4, 2, 0])
        self.assertEqual(report["missing"], ["absent-1.0.0", "z-1.0.0"])
        self.assertEqual(report["without_notice"], ["other-1.0.0", "silent-1.0.0"])
        with self.assertRaises(ValueError):
            self.collect(require_all=True)
        self.assertEqual(unpacked.read_bytes(), b"unpacked")
        self.assertFalse((self.cache/"absent-1.0.0.crate").exists())

    def test_bad_lock_inputs(self):
        good = entry("demo")
        for other in (entry("demo", b"conflict"), entry("../name"),
                      entry("other").split("checksum =")[0], entry("other").split("source =")[0],
                      entry("other").replace(REGISTRY, "registry+https://example.invalid/index")):
            with self.subTest(other=other), self.assertRaises(ValueError):
                self.locks(good, other)
                self.collect()

    def test_changed_or_malformed_archive(self):
        locked = self.crate("demo", [("LICENSE", b"text")])
        self.locks(locked)
        self.crate("demo", [("LICENSE", b"different")], extra=True)
        with self.assertRaises(ValueError):
            self.collect(extra_cache=self.extra)
        (self.cache/"demo-1.0.0.crate").write_bytes(b"broken")
        for row in (locked, entry("demo", b"broken")):
            with self.subTest(row=row), self.assertRaises(ValueError):
                self.locks(row)
                self.collect()

    @unittest.skipIf(os.name == "nt", "Creating links can require special Windows permissions")
    def test_linked_archive(self):
        self.locks(self.crate("demo", [("LICENSE", b"text")], extra=True))
        archive = "demo-1.0.0.crate"
        (self.cache/archive).symlink_to(self.extra/archive)
        with self.assertRaises(ValueError):
            self.collect()

    def test_reject_invalid_notice_entries(self):
        for content in (None, b"", b"bad\0text", b"\xff", b"x" * (1024 * 1024 + 1)):
            with self.subTest(size=None if content is None else len(content)):
                self.locks(self.crate("demo", [("LICENSE", content)]))
                with self.assertRaises(ValueError):
                    self.collect()
        self.locks(self.crate("demo", [("LICENSE", b"a"), ("LICENSE", b"b")]))
        with self.assertRaises(ValueError):
            self.collect()


if __name__ == "__main__":
    unittest.main()
