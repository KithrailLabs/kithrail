"""The portable fixture cannot grant permission for native x86-only checks."""
import argparse
import contextlib
import io
import unittest
from pathlib import Path

from devkit import layer_options, resolve_layer_options


class StudioRegistry(unittest.TestCase):
    def options(self, arch, *flags):
        parser = argparse.ArgumentParser()
        layer_options(parser)
        with contextlib.redirect_stderr(io.StringIO()):
            options = parser.parse_args(list(flags))
            resolve_layer_options(parser, options, arch)
        return options

    def test_portable_registry_is_opt_in_and_uses_the_display(self):
        for arch in ["aarch64", "x86_64"]:
            base = self.options(arch, "--game")
            self.assertIsNone(base.studio_registry)
            opts = self.options(arch, "--studio-registry", "cache", "--pilot-sha256", "a"*64)
            self.assertEqual(opts.studio_registry, Path("cache"))
            self.assertTrue(opts.display and opts.game)
            self.assertFalse(opts.blender or opts.pilot or opts.cargo_layer)

    def test_full_pilot_stays_x86_only(self):
        for flags in [("--pilot", "dir"), ("--studio-registry", "dir", "--blender")]:
            with self.assertRaises(SystemExit):
                self.options("aarch64", *flags, "--pilot-sha256", "a"*64)
        opts = self.options("x86_64", "--pilot", "dir", "--pilot-sha256", "a"*64)
        self.assertTrue(opts.display and opts.game and opts.blender)
        self.assertEqual(opts.pilot, Path("dir"))

    def test_registry_digest_must_be_explicit_and_bound_to_a_pilot(self):
        for flags in [("--pilot","dir"),("--studio-registry","cache","--pilot-sha256","a"),
                      ("--pilot-sha256","a"*64)]:
            with self.assertRaises(SystemExit):
                self.options("x86_64", *flags)

    def test_distinct_registries_cannot_be_combined(self):
        for flags in [("--pilot", "other"), ("--cargo-layer", "other", "--cargo-sha256", "x"),
                      ("--cargo-sha256", "x")]:
            with self.assertRaises(SystemExit):
                self.options("x86_64", "--studio-registry", "dir", *flags)
