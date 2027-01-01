"""Exercise notice cache preparation without connecting to any service."""
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import call, patch

import prepare_notices as helper

TEXT = b"exact public notice\n"
PIN = sha256(TEXT).hexdigest()
RAW = "https://raw.githubusercontent.com"
PATH = "/team/my-lib/" + "a"*40 + "/LICENSE-MIT"
ARCHIVE = b"opaque crate bytes, never unpacked"
KEY = "my-2-lib-1.0.0-beta.1+extra"


def entry(name, version, data):
    return (f'[[package]]\nname = "{name}"\nversion = "{version}"\n'
            f'source = "{helper.rust.REGISTRY}"\nchecksum = "{sha256(data).hexdigest()}"\n')


def response(body=TEXT, status=200, length=None):
    result = BytesIO(body)
    result.status = status
    result.getheader = lambda name: length
    return result


class PrepareNotices(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name).resolve()
        self.src, self.home, self.dest = self.root/"src", self.root/"cargo", self.root/"out"
        self.cache = self.home/"registry/cache/index.crates.io-1949cf8c6b5b557f"
        self.cache.mkdir(parents=True)
        (self.src/"workers/inference").mkdir(parents=True)
        self.runtime = self.src/"Cargo.lock"
        self.runtime.write_text('package = []\n')
        self.worker = self.src/"workers/inference/Cargo.lock"
        self.worker.write_text('package = []\n')
        self.urls = {PIN: RAW + PATH}
        module = SimpleNamespace(urls=lambda root: self.urls)
        self.enterContext(patch.dict(sys.modules, {"notice_sources": module}))
        self.enterContext(patch.object(helper, "HERE", self.src/"scripts"))
        self.enterContext(patch.object(helper.rust, "cargo_home", return_value=self.home))
        self.https = self.enterContext(patch.object(helper, "HTTPSConnection"))
        self.connection = self.https.return_value

    def test_only_missing_crates_and_unique_upstream_notices(self):
        cached = self.cache/"demo-1.0.0.crate"
        cached.write_bytes(b"cached")
        self.runtime.write_text(entry("demo", "1.0.0", b"cached"))
        self.worker.write_text(entry("my-2-lib", "1.0.0-beta.1+extra", ARCHIVE))
        self.connection.getresponse.side_effect = [response(ARCHIVE), response()]
        self.assertEqual(helper.prepare(self.dest), {"archives": 1, "notices": 1})
        self.assertEqual(self.https.call_args_list, [call("static.crates.io", timeout=60),
                                                    call("raw.githubusercontent.com", timeout=60)])
        self.assertEqual(self.connection.request.call_args_list,
                         [call("GET", f"/crates/my-2-lib/{KEY}.crate"), call("GET", PATH)])
        self.assertEqual({p.name: p.read_bytes() for p in self.dest.iterdir()},
                         {KEY+".crate": ARCHIVE, PIN+".txt": TEXT})
        self.assertEqual(list(self.cache.iterdir()), [cached])
        self.assertEqual(cached.read_bytes(), b"cached")

    def test_bad_cache_never_repaired_or_replaced(self):
        self.runtime.write_text(entry("demo", "1.0.0", ARCHIVE))
        bad = self.cache/"demo-1.0.0.crate"
        bad.write_bytes(b"wrong")
        with self.assertRaises(ValueError):
            helper.prepare(self.dest)
        self.https.assert_not_called()
        self.assertEqual(bad.read_bytes(), b"wrong")

    def test_untrusted_sources_rejected_before_any_request(self):
        for url in ("http://raw.githubusercontent.com"+PATH, RAW+".invalid"+PATH,
                    "https://user@raw.githubusercontent.com"+PATH, RAW+PATH+"?ref=other",
                    RAW+PATH.replace("a"*40, "main"), RAW+PATH.replace("LICENSE-MIT", "a/LICENSE")):
            self.urls[PIN] = url
            with self.subTest(url=url), self.assertRaises(ValueError):
                helper.prepare(self.dest)
        self.https.assert_not_called()

    def test_redirect_bad_digest_or_oversized_notice_discards_stage(self):
        self.worker.write_text(entry("demo", "1.0.0", ARCHIVE))
        for bad in (response(status=302), response(b"different"), response(length="65537"),
                    response(b"x"*65537)):
            self.connection.getresponse.side_effect = [response(ARCHIVE), bad]
            with self.assertRaises(ValueError):
                helper.prepare(self.dest)
            self.assertFalse(self.dest.exists())
            self.assertFalse(list(self.root.glob("kr-notices-*")))
        self.assertEqual(self.https.call_count, 8)
        self.assertEqual(self.connection.close.call_count, 8)

    def test_reject_oversize_or_changed_crate(self):
        self.worker.write_text(entry("demo", "1.0.0", ARCHIVE))
        for bad in (response(ARCHIVE, length=str(64*1024*1024+1)), response(b"other")):
            self.connection.getresponse.return_value = bad
            with self.assertRaises(ValueError):
                helper.prepare(self.dest)
            self.assertFalse(self.dest.exists())

    def test_pinned_notice_still_needs_valid_text(self):
        for invalid in (b"bad\0text", b"\xff"):
            self.urls = {sha256(invalid).hexdigest(): RAW + PATH}
            self.connection.getresponse.return_value = response(invalid)
            with self.assertRaises(ValueError):
                helper.prepare(self.dest)
            self.assertFalse(self.dest.exists())

    def test_destination_cannot_overwrite_or_populate_the_checkout_or_registry(self):
        for path in (self.src/"new", self.cache/"new", self.root):
            with self.subTest(path=path), self.assertRaises(ValueError):
                helper.prepare(path)
        self.https.assert_not_called()

        def concurrent_creation():
            self.dest.write_bytes(b"preserve")
            return response()

        self.connection.getresponse.side_effect = concurrent_creation
        with self.assertRaises(FileExistsError):
            helper.prepare(self.dest)
        self.assertEqual(self.dest.read_bytes(), b"preserve")
        self.assertFalse(list(self.root.glob("kr-notices-*")))


if __name__ == "__main__":
    unittest.main()
