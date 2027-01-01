"""Check the isolated CPU diagnostics without booting a VM or using a model."""
import gzip
import io
import json
from pathlib import Path
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import probe_inference as probe


def executable(arch):
    machine = {"aarch64": 183, "x86_64": 62}[arch]
    return b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x02\x00" + machine.to_bytes(2, "little") + bytes(44)


class LinuxCpu(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch("platform.system", return_value="Darwin"))
        self.enterContext(patch("platform.machine", return_value="arm64"))
        self.enterContext(patch("shutil.which", return_value="/test/qemu-system-aarch64"))
        self.enterContext(patch.dict(probe.APK_DIGESTS))
        self.boot = Mock()

    def fixture(self, arch="aarch64"):
        binary = executable(arch)
        probe_file, daemon, worker = [self.root/name for name in ("probe", "daemon", "worker")]
        for path in (probe_file, daemon, worker):
            path.write_bytes(binary)
        apk = self.root/probe.BWRAP
        with tarfile.open(apk, "w:gz") as package:
            name = tarfile.TarInfo("usr/bin/bwrap.static")
            name.size = len(binary)
            package.addfile(name, io.BytesIO(binary))
        probe.APK_DIGESTS[arch] = probe.sha(apk.read_bytes())
        kernel = bytes(24) + b"\x0a" + bytes(31) + b"ARMd" + bytes(4)
        init = gzip.compress(b"\ninsmod /modules/virtio_blk.ko\n")
        manifest = json.dumps(dict(version=1, arch=arch, kernel_sha256=probe.sha(kernel),
                                   initrd_sha256=probe.sha(init))).encode()
        (self.root/"kernel").write_bytes(kernel)
        (self.root/"initramfs.gz").write_bytes(init)
        (self.root/"image.json").write_bytes(manifest)
        weights = self.root/"mock.gguf"
        data = b"unit test"
        weights.write_bytes(data)
        self.enterContext(patch.object(probe, "WEIGHT_BYTES", len(data)))
        self.enterContext(patch.object(probe, "WEIGHT_SHA256", probe.sha(data)))
        return SimpleNamespace(image=self.root, cache=self.root, model_probe=probe_file, verbose=False,
                               image_sha256=probe.sha(manifest), benchmark=(daemon, worker, weights))

    def test_arm_guest_has_no_uplink_or_host_mount_and_benchmark_uses_only_copied_bytes(self):
        args = self.fixture()

        def capture(command, folder, marker, timeout, verbose):
            self.assertEqual(command[0], "/test/qemu-system-aarch64")
            for flag, value in (("-accel", "hvf"), ("-nic", "none"), ("-cpu", "host"),
                                ("-smp", "2"), ("-m", "4096"), ("-monitor", "none")):
                self.assertEqual(command[command.index(flag)+1], value)
            self.assertTrue({"-netdev", "-virtfs", "-fsdev", "-hda"}.isdisjoint(command))
            self.assertIn("readonly=on", command[command.index("-drive")+1])
            self.assertIn("console=ttyAMA0", command[command.index("-append")+1])
            self.assertNotIn("pci=off", command[command.index("-append")+1])
            self.assertEqual((folder/"model.raw").read_bytes(), b"unit test".ljust(512, b"\0"))
            self.assertEqual((folder/"kernel").read_bytes(), (args.image/"kernel").read_bytes())
            initrd = gzip.decompress(Path(command[command.index("-initrd")+1]).read_bytes())
            self.assertIn(b'test "$(id -u)" = 1000', initrd)
            self.assertIn(b'/usr/bin/bwrap --unshare-all', initrd)
            self.assertIn(b'test "$(uname -m)" = aarch64', initrd)
            self.assertIn(b'/sbin/kithraild benchmark /sbin/kithrail-model /weights.gguf --threads 2', initrd)
            self.assertEqual(marker, b"Kithrail Linux inference benchmark passed")

        self.boot.side_effect = capture
        probe.arm64_guest(args, self.boot)
        self.boot.assert_called_once()
        self.assertFalse(self.boot.call_args.args[1].exists())

    def test_isolation_only_and_existing_x86_path(self):
        args = self.fixture()
        args.benchmark = None
        probe.arm64_guest(args, self.boot)
        trial, _, marker, *_ = self.boot.call_args.args
        self.assertNotIn("-drive", trial)
        self.assertEqual(trial[trial.index("-m")+1], "512")
        self.assertEqual(marker, b"Kithrail Bubblewrap isolation passed")
        args = self.fixture("x86_64")
        original = ["qemu-system-x86_64", "-accel", "tcg", "-m", "512", "-initrd", "old", "-append", ""]
        probe.run(args, original, self.root, self.root/"disk", self.boot)
        trial, _, marker, *_ = self.boot.call_args.args
        self.assertIn("console=ttyS0", trial[trial.index("-append")+1])
        self.assertIn("pci=off", trial[trial.index("-append")+1])
        self.assertEqual(trial[trial.index("-accel")+1], "tcg")
        self.assertEqual(marker, b"Kithrail Linux inference benchmark passed")
        self.assertEqual(original[original.index("-initrd")+1], "old")

    def test_arm_guest_rejects_mixed_inputs_before_launch(self):
        for changed in ("kernel", "initramfs.gz", "image.json", "manifest_arch", "rehashed_kernel",
                        "apk", "rehashed_apk", "probe", "daemon", "worker", "mock.gguf"):
            with self.subTest(changed=changed):
                args = self.fixture()
                if changed in ("manifest_arch", "rehashed_kernel"):
                    manifest = json.loads((self.root/"image.json").read_bytes())
                    if changed == "manifest_arch":
                        manifest["arch"] = "x86_64"
                    else:
                        (self.root/"kernel").write_bytes(executable("x86_64"))
                        manifest["kernel_sha256"] = probe.sha(executable("x86_64"))
                    data = json.dumps(manifest).encode()
                    (self.root/"image.json").write_bytes(data)
                    args.image_sha256 = probe.sha(data)
                elif changed == "rehashed_apk":
                    package = self.root/probe.BWRAP
                    with tarfile.open(package, "w:gz") as f:
                        item = tarfile.TarInfo("usr/bin/bwrap.static")
                        item.size = 64
                        f.addfile(item, io.BytesIO(executable("x86_64")))
                    probe.APK_DIGESTS["aarch64"] = probe.sha(package.read_bytes())
                elif changed == "mock.gguf":
                    (self.root/changed).write_bytes(b"wrong pin")
                else:
                    (self.root/(probe.BWRAP if changed == "apk" else changed)).write_bytes(executable("x86_64"))
                with self.assertRaises(ValueError):
                    probe.arm64_guest(args, self.boot)
                self.boot.assert_not_called()

    def test_incompatible_hardware_cannot_fall_back_to_translation(self):
        with patch("platform.machine", return_value="x86_64"), self.assertRaisesRegex(ValueError, "HVF"):
            probe.arm64_guest(self.fixture(), self.boot)
        self.boot.assert_not_called()
