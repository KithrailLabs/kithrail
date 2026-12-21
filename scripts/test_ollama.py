"""Guard the opt-in real-weight trial against accidental or ambiguous imports."""
import contextlib
import copy
import io
import unittest

from verify_ollama import options, reviewed_model


class OllamaTrial(unittest.TestCase):
    def setUp(self):
        self.tag = "example:chat"
        self.sha = "d"*64
        self.flags = ["--binary", "kithraild", "--library", "library"]
        self.args = options(self.flags+["--tag", self.tag, "--approved-sha256", self.sha])
        self.row = dict(reference=self.tag, expected="snapshot", candidate={
            "model": {"license": "MIT", "sha256": self.sha},
            "built_in": False, "license_sha256": "c"*64})

    def test_requires_exact_reviewed_tag_and_digest(self):
        for tag, digest in [("default", self.sha), (self.tag, "d"), (self.tag, "Z"*64)]:
            with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                options(self.flags+["--tag",tag,"--approved-sha256",digest])
        self.assertFalse(self.args.while_active)
        self.assertEqual(reviewed_model([self.row], self.args), self.row)

    def test_refuses_substitution_before_enabling_compute(self):
        for rows in [[], [self.row, self.row], [dict(self.row, reference="model:latest")],
                     [dict(self.row, expected=None)], [dict(self.row, reason="Unsupported")]]:
            with self.assertRaises(RuntimeError):
                reviewed_model(rows, self.args)
        for changes in [{"built_in": True}, {"license_sha256": None},
                        {"model": {"license":"MIT","sha256":"a"*64}},
                        {"model": {"license":"CC-BY-NC-4.0","sha256":self.sha}}]:
            row=copy.deepcopy(self.row)
            row["candidate"].update(changes)
            with self.assertRaises(RuntimeError):
                reviewed_model([row], self.args)
