"""Exercise public guest-tool downloads without contacting a package host."""
import hashlib
import http.client
import io
from pathlib import Path
import ssl
import tempfile
import unittest
from unittest.mock import patch
import urllib.error

import devkit


class GuestDownloads(unittest.TestCase):
    url = "https://static.rust-lang.org/dist/fixture.tar.xz"
    payload = b"verified package"
    digest = hashlib.sha256(payload).hexdigest()

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.cache = Path(directory.name)
        self.open = self.enterContext(patch("devkit.urllib.request.urlopen"))
        self.sleep = self.enterContext(patch("devkit.time.sleep"))
        self.enterContext(patch("sys.stdout", new_callable=io.StringIO))

    def get(self, offline=False):
        return devkit.get(self.cache, self.url, self.digest, len(self.payload), offline)

    @staticmethod
    def response(code, after=None):
        headers = {} if after is None else {"Retry-After":after}
        return urllib.error.HTTPError(
            "https://redirect.invalid/file?private-parameter", code, "private-reason",
            headers, io.BytesIO(b"private body"))

    def test_access_denial_names_the_original_package_and_stops(self):
        denial = self.response(403, "2")
        self.open.side_effect = denial
        with self.assertRaises(RuntimeError) as caught:
            self.get()
        self.assertEqual(str(caught.exception),
                         "Could not fetch static.rust-lang.org/fixture.tar.xz (HTTP 403)")
        self.assertTrue(denial.closed)
        self.assertEqual(self.open.call_count, 1)
        self.sleep.assert_not_called()
        self.assertEqual(list(self.cache.iterdir()), [])

    def test_temporary_errors_start_fresh_then_use_verified_cache_offline(self):
        self.open.side_effect = [self.response(429, "4"), self.response(503), io.BytesIO(self.payload)]
        path = self.get()
        self.assertEqual(path.read_bytes(), self.payload)
        self.assertEqual(self.get(offline=True), path)
        self.assertEqual(self.open.call_count, 3)
        self.assertEqual([c.args[0] for c in self.sleep.call_args_list], [4, 2])
        for call in self.open.call_args_list:
            request = call.args[0]
            self.assertEqual(request.full_url, self.url)
            self.assertEqual(request.get_header("User-agent"), devkit.USER_AGENT)
        path.write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "Invalid cached package"):
            self.get()
        self.assertEqual(self.open.call_count, 3)

    def test_truncated_transfers_and_timeouts_are_bounded(self):
        self.open.side_effect = [
            http.client.IncompleteRead(b"partial"),
            urllib.error.URLError(TimeoutError()),
            ConnectionResetError(),
        ]
        with self.assertRaisesRegex(RuntimeError, "ConnectionResetError"):
            self.get()
        self.assertEqual(self.open.call_count, 3)
        self.assertEqual(self.sleep.call_count, 2)
        self.assertEqual(list(self.cache.iterdir()), [])

    def test_invalid_downloads_long_delays_and_tls_failures_stop(self):
        for reply, kind, reason in [
            (io.BytesIO(b"wrong"), ValueError, "Hash mismatch"),
            (io.BytesIO(self.payload+b"!"), ValueError, "exceeds limit"),
            (self.response(429, "3600"), RuntimeError, "HTTP 429"),
            (self.response(503, "Wed, 23 Dec 2026 04:00:00 GMT"), RuntimeError, "HTTP 503"),
            (urllib.error.URLError(ssl.SSLCertVerificationError()), RuntimeError, "SSLCertVerificationError"),
        ]:
            with self.subTest(reason=reason):
                self.open.reset_mock()
                self.open.side_effect = [reply]
                with self.assertRaisesRegex(kind, reason):
                    self.get()
                self.assertEqual(self.open.call_count, 1)
                self.sleep.assert_not_called()
                self.assertEqual(list(self.cache.iterdir()), [])

    def test_no_request_for_offline_misses_or_unknown_sources(self):
        with self.assertRaisesRegex(ValueError, "Missing cached tool"):
            self.get(offline=True)
        for url in ("https://other.invalid/tool", self.url+"?query", self.url+"#fragment",
                    self.url+"/..", self.url+"/unexpected\nline"):
            with self.assertRaisesRegex(ValueError, "Unapproved package source"):
                devkit.get(self.cache, url, self.digest, len(self.payload), False)
        self.open.assert_not_called()
