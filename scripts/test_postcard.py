"""Reproduce the transport source pin without running the dependency's own build."""
import hashlib
import json
import os
from pathlib import Path
import tarfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "postcard-1.2.0"
MIRROR = ROOT / "crates/core/vendor" / PACKAGE
# Crates.io checksum. VCS f02e1047fb7fcab023000aa63ffca06fea44836e, source/postcard.
ARCHIVE = "5431b3dcfdf6d1985c87d11f267a171c0dec0a8cd544c6727b747d36365f1fca"
TREE = "c7793a1819415688e00a9b9571c411e015c32dd39277edf608bb3570f08bfd23"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


class PostcardMirror(unittest.TestCase):
    def upstream_files(self):
        files = {}
        for item in MIRROR.rglob("*"):
            self.assertFalse(item.is_symlink(), item)
            if item.is_file():
                files[item.relative_to(MIRROR).as_posix()] = item.read_bytes()
        manifest = files["Cargo.toml"]
        package = tomllib.loads(manifest.decode())
        self.assertEqual(package["package"]["version"], "1.2.0")
        self.assertIs(package["package"]["publish"], False)
        self.assertEqual(package["features"]["default"], [])
        # The archived manifest and the mirrored manifest differ only in those two lines.
        for before, after in [(b"[package]\npublish = false\n", b"[package]\n"),
                              (b"default = []", b'default = ["heapless-cas"]')]:
            self.assertEqual(manifest.count(before), 1)
            manifest = manifest.replace(before, after)
        files["Cargo.toml"] = manifest
        return files

    def test_exact_tree_and_resolved_features(self):
        hashes = {name: sha256(raw) for name, raw in self.upstream_files().items()}
        self.assertEqual(sha256(json.dumps(hashes, sort_keys=True).encode()), TREE)
        lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
        versions = [p for p in lock["package"] if p["name"] == "postcard"]
        self.assertEqual([p["version"] for p in versions], ["1.2.0"])
        self.assertNotIn("source", versions[0])
        self.assertFalse(any(dep.startswith("heapless") for dep in versions[0]["dependencies"]))
        self.assertNotIn(("heapless", "0.7.17"), [(p["name"], p["version"])
                                                 for p in lock["package"]])

    def test_against_registry_archive_when_available(self):
        if archive := os.getenv("KITHRAIL_POSTCARD_ARCHIVE"):
            path = Path(archive)
        else:
            cargo = Path(os.getenv("CARGO_HOME", Path.home() / ".cargo"))
            path = next((cargo / "registry/cache").glob(f"*/{PACKAGE}.crate"), None)
            if path is None:
                self.skipTest("No registry archive cached. The offline source pin still runs.")
        self.assertEqual(sha256(path.read_bytes()), ARCHIVE)
        with tarfile.open(path, "r:gz") as original:
            # These files are registry metadata, unused by the application build.
            files = {member.name.removeprefix(f"{PACKAGE}/"): original.extractfile(member).read()
                     for member in original if member.isfile()
                     and member.name not in {f"{PACKAGE}/Cargo.lock", f"{PACKAGE}/.cargo_vcs_info.json"}}
        self.assertEqual(files, self.upstream_files())


if __name__ == "__main__":
    unittest.main()
