"""Build reproducibility and input-integrity checks for the CPU lookup."""
import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import model_build


class ModelBuild(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.root = Path(root.name)
        self.worker = Path(__file__).resolve().parents[1] / "workers/inference"

    def test_archive_is_verified_before_extraction(self):
        with self.assertRaisesRegex(ValueError, "integrity"):
            model_build.install_lookup(self.worker, self.root, b"an unapproved library")
        with self.assertRaisesRegex(ValueError, "integrity"):
            model_build.install_pages(self.worker, self.root, b"an unapproved reader")
        self.assertEqual(list(self.root.iterdir()), [])

    def test_require_locked_source(self):
        (self.root / "Cargo.lock").write_text('name = "mistralrs-core"\nversion = "0.9.0"')
        with self.assertRaisesRegex(ValueError, "lock"):
            model_build.read_engine(self.root, {}, True)

    def test_source_drift_aborts_before_writing(self):
        for altered in ["", "old old"]:
            file = self.root / "loader.rs"
            file.write_text(altered)
            with self.assertRaisesRegex(ValueError, "locked"):
                model_build.edit_verified(file, [("old", "new")])
            self.assertEqual(file.read_text(), altered)

    def test_offline_never_downloads(self):
        with patch("model_build.subprocess.run") as run:
            with self.assertRaisesRegex(ValueError, "cache"):
                model_build.lookup_config(self.worker, self.root, {"CARGO_HOME": str(self.root)}, True)
            run.assert_not_called()

    def test_unexpected_neon_source_aborts_without_edit(self):
        file = self.root / "neon.rs"
        file.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "locked NEON"):
            model_build.install_dots(file)
        self.assertEqual(file.read_bytes(), b"changed")

    def test_first_download_reads_only_the_verified_registry_archive(self):
        content = b"source fixture"
        checksum = hashlib.sha256(content).hexdigest()
        (self.root / "Cargo.lock").write_text(
            'name = "fixture"\nversion = "1.0.0"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
            f'checksum = "{checksum}"\n'
        )
        env = {"CARGO_HOME": str(self.root / "cargo")}
        archive = Path(env["CARGO_HOME"]) / "registry/cache/registry-id/fixture-1.0.0.crate"

        def fetch(command, **options):
            self.assertEqual(command, ["cargo", "info", "--registry", "crates-io", "fixture@1.0.0"])
            self.assertEqual(options["env"], env)
            self.assertTrue(Path(options["cwd"]).is_dir())
            archive.parent.mkdir(parents=True)
            archive.write_bytes(content)

        def source():
            return model_build.read_engine(self.root, env, False, "fixture", "1.0.0", checksum)

        with patch("model_build.subprocess.run", side_effect=fetch) as run:
            self.assertEqual(source(), content)
            self.assertEqual(source(), content)
            archive.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "invalid"):
                source()
            run.assert_called_once()

    def test_target_notices_follow_the_worker_platform(self):
        from package import lookup_notices
        mac, linux = self.root / "mac", self.root / "linux"
        lookup_notices(self.worker, linux, mac=False)
        lookup_notices(self.worker, mac, mac=True)
        for data in [mac,linux]:
            self.assertEqual((data / "licenses/mistralrs/lookup.rs").read_bytes(), (self.worker / "lookup.rs").read_bytes())
        self.assertFalse((linux / "licenses/candle-core/pages.rs").exists())
        self.assertEqual((mac / "licenses/candle-core/pages.rs").read_bytes(), (self.worker / "pages.rs").read_bytes())
        for name in ("arm.rs", "arm_k.rs"):
            self.assertFalse((linux / "licenses/candle-core" / name).exists())
            self.assertEqual((mac / "licenses/candle-core" / name).read_bytes(), (self.worker / name).read_bytes())

    def test_pinned_archive_if_available(self):
        cargo = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
        if not any((cargo / "registry/cache").glob("*/" + model_build.PACKAGE + ".crate")):
            self.skipTest("no local model build cache")
        config = model_build.lookup_config(self.worker, self.root, offline=True)
        models = self.root / model_build.PACKAGE / "src/models"
        self.assertEqual(config[0], "--config")
        self.assertIn(str(self.root.resolve()), config[1])
        self.assertIn("TokenLookup::new(", (models / "quantized_qwen3.rs").read_text())
        self.assertIn("TokenLookup::new(", (models / "quantized_qwen.rs").read_text())
        if model_build.sys.platform == "darwin":
            quantized = self.root / model_build.CANDLE_PACKAGE / "src/quantized"
            self.assertIn(str(quantized.parents[1].resolve()), config[-1])
            self.assertIn("kithrail_pages::load", (quantized / "gguf_file.rs").read_text())
            self.assertEqual((quantized / "kithrail_pages.rs").read_bytes(), (self.worker / "pages.rs").read_bytes())
            for name in ("arm.rs", "arm_k.rs"):
                self.assertEqual((quantized / name).read_bytes(), (self.worker / name).read_bytes())
            neon = (quantized / "neon.rs").read_text()
            self.assertEqual((neon.count("folded("), neon.count("ordered(")), (16, 2))
            self.assertIn(f"#[cfg({model_build.APPLE_DOT})]", neon)
            self.assertIn("use self::vdotq_s32 as ordered;", neon)
        self.assertEqual((models / "kithrail_lookup.rs").read_bytes(), (self.worker / "lookup.rs").read_bytes())
        (self.root / "linux").mkdir(mode=0o700)
        config = model_build.lookup_config(self.worker, self.root / "linux", offline=True, mac=False)
        self.assertIn("patch.crates-io.candle-core",config[-1])
        manifest = self.root / "linux" / model_build.CANDLE_PACKAGE / "Cargo.toml"
        self.assertIn(f'version = "={model_build.ZIP}"', manifest.read_text())
        self.assertNotIn("kithrail_pages", (manifest.parent / "src/quantized/gguf_file.rs").read_text())
        self.assertFalse((manifest.parent / "src/quantized/arm.rs").exists())
        self.assertFalse((manifest.parent / "src/quantized/arm_k.rs").exists())
        self.assertEqual(hashlib.sha256((manifest.parent / "src/quantized/neon.rs").read_bytes()).hexdigest(),
                         model_build.NEON_CHECKSUM)
        self.assertIn("mistralrs-core",config[1])
        with self.assertRaises(FileExistsError):
            model_build.lookup_config(self.worker, self.root, offline=True)


if __name__ == "__main__":
    unittest.main()
