"""Check package staging and disk selection using only temporary fixtures."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from package import reuse_tools, sha, stage_sources


class SourceStaging(unittest.TestCase):
    def test_old_export_cannot_reuse_previous_crate_timestamps(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)/"export"
            staged=Path(tmp)/"stage"
            inputs=("Cargo.toml","Cargo.lock","scripts/check_threads.rs",
                    "crates/inference/src/worker.rs","desktop/src-tauri/src/main.rs",
                    "examples/sample","workers/inference/src/main.rs")
            old=946684800
            for name in inputs:
                source=root/name
                source.parent.mkdir(parents=True,exist_ok=True)
                source.write_text("changed "+name)
                os.utime(source,(old,old))
            (root/"examples/sample").chmod(0o755)
            (root/"crates/target").mkdir()
            (root/"crates/target/old").write_text("cached")
            stage_sources(root,staged)
            for name in inputs:
                with self.subTest(name=name):
                    self.assertEqual((root/name).read_bytes(),(staged/name).read_bytes())
                    self.assertEqual((root/name).stat().st_mtime,old)
                    self.assertGreater((staged/name).stat().st_mtime,old)
            if os.name=="posix":
                self.assertTrue(os.access(staged/"examples/sample",os.X_OK))
                self.assertFalse(os.access(staged/"crates/inference/src/worker.rs",os.X_OK))
            self.assertFalse((staged/"crates/target").exists())


class CachedTools(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root=Path(tmp.name)
        self.source=root/"cached"
        self.image=root/"image"
        self.source.mkdir()
        self.image.mkdir()
        self.lock=root/"lock"
        base={"version":1,"arch":"x86_64"}
        self.current=dict(base,kernel_sha256="new",initrd_sha256="new guest",source_layer=1,protected_inputs=1,display_cue=1)
        (self.image/"image.json").write_text(json.dumps(self.current))
        lock=dict(base,toolchains={"rust":"1.99.1"})
        self.lock.write_text(json.dumps(lock))
        (self.source/"tools.ext4").write_bytes(b"tools")
        self.original=dict(lock,tool_lock_sha256=sha(self.lock),tools_sha256=sha(self.source/"tools.ext4"),
                           kernel_sha256="old",initrd_sha256="old guest",unexpected="ignore",display_cue=0)
        self.manifest=self.source/"image.json"
        self.manifest.write_text(json.dumps(self.original))
        self.digest=sha(self.manifest)

    def apply(self):
        reuse_tools((self.source,self.digest),self.image,self.lock,16)

    def test_only_disk_fields_cross_builds(self):
        self.apply()
        fields={k:self.original[k] for k in ("toolchains","tool_lock_sha256","tools_sha256")}
        self.assertEqual(json.loads((self.image/"image.json").read_text()),{**self.current,**fields})
        self.assertEqual((self.image/"tools.ext4").read_bytes(),b"tools")
        with self.assertRaises(ValueError):
            self.apply()

    def test_manifest_pinned_separately(self):
        self.manifest.write_text(json.dumps(dict(self.original,tools_sha256="wrong")))
        with self.assertRaises(ValueError):
            self.apply()

    def test_disk_change_refused(self):
        (self.source/"tools.ext4").write_bytes(b"changed")
        with self.assertRaises(ValueError):
            self.apply()
        self.assertFalse((self.image/"tools.ext4").exists())

    def test_inventory_must_still_match(self):
        self.lock.write_text(self.lock.read_text()+" ")
        with self.assertRaises(ValueError):
            self.apply()

    def test_no_disk_links(self):
        original=self.source/"tools.ext4"
        original.rename(self.source/"other")
        original.symlink_to("other")
        with self.assertRaises(ValueError):
            self.apply()


if __name__=="__main__":
    unittest.main()
