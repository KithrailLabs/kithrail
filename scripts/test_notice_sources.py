"""Exercise the notice index with no network or developer cache."""
from hashlib import sha256
import json
from pathlib import Path
import tempfile
import unittest

import notice_sources as sources
import rust_notices as rust


class Supplement(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.path = self.root / sources.INDEX
        self.path.parent.mkdir()
        self.text = b"Example notice\r\n"
        self.pin = sha256(self.text).hexdigest()
        self.file = self.root / (self.pin + ".txt")
        self.row = dict(crates={"test-1.0.0": "MIT"}, files={"LICENSE": self.pin},
                        repo="sample-org/sample", revision="1"*40)
        self.index = dict(format=1, archives_sha256="a"*64, sources=[self.row],
                          review={"review-2.0.0": "BSD-3-Clause"})
        self.report = dict(archives_sha256="a"*64, missing=[],
                           without_notice=["test-1.0.0", "review-2.0.0"])

    def render(self, strict=False):
        self.path.write_text(json.dumps(self.index))
        return sources.render(self.root, self.report, self.root, strict=strict)

    def test_absent_notice_stays_visible(self):
        text = self.render()
        self.assertIn(b"review-2.0.0  [BSD-3-Clause]", text)
        self.assertIn(b"test-1.0.0  [MIT]", text)
        self.assertIn(b"Upstream texts missing", text)
        self.assertEqual(self.report["upstream_missing"], [self.pin])
        self.assertEqual(self.report["separate_review"], ["review-2.0.0"])
        with self.assertRaises(ValueError):
            self.render(strict=True)

    def test_exact_bytes_once_with_both_references(self):
        self.file.write_bytes(self.text)
        self.index["sources"].append(dict(self.row, crates={"also-1.0.0": "MIT"}, revision="2"*40))
        self.report["without_notice"].append("also-1.0.0")
        text = self.render(strict=True)
        self.assertEqual(text.count(self.text), 1)
        for rev in ("1"*40, "2"*40):
            self.assertIn(rev.encode(), text)
        self.assertEqual(len(sources.urls(self.root)), 1)
        self.assertEqual(self.report["upstream_missing"], [])
        self.assertEqual(self.report["upstream_texts"], 1)
        self.file.write_bytes(self.text.replace(b"\r", b""))
        with self.assertRaises(ValueError):
            self.render()

    def test_no_substitution_of_unchecked_terms_or_revisions(self):
        for change in (dict(repo="example.org/../test"), dict(files={"../COPYING": self.pin}),
                       dict(revision="main"), dict(files={"LICENSE": "unverified"}),
                       dict(crates={"review-2.0.0": "MIT"})):
            self.index["sources"] = [{**self.row, **change}]
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.render()

    def test_omitted_archives_still_need_their_own_notice_check(self):
        self.report["missing"] = ["test-1.0.0"]
        with self.assertRaises(ValueError):
            self.render()
        self.report["without_notice"] = ["review-2.0.0"]
        self.assertIn(b"test-1.0.0", self.render())
        self.report["archives_sha256"] = "b"*64
        with self.assertRaises(ValueError):
            self.render()

    def test_catalog_tracks_the_locked_dependency_identities(self):
        root = Path(__file__).resolve().parents[1]
        data = sources.catalog(root)
        locked = rust.packages(root)
        pin = sha256((json.dumps(locked, separators=(",", ":"), sort_keys=True) + "\n").encode())
        self.assertEqual(data["archives_sha256"], pin.hexdigest())
        self.assertLessEqual(data["review"].keys(), locked.keys())
        for row in data["sources"]:
            self.assertLessEqual(row["crates"].keys(), locked.keys())
        self.assertTrue(all(url.startswith("https://raw.githubusercontent.com/")
                            for url in sources.urls(root).values()))


if __name__ == "__main__":
    unittest.main()
