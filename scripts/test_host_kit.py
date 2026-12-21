"""Exercise the guest limits readout without performing a host installation."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest


class Limits(unittest.TestCase):
    def test_only_vm_limits_are_exposed_and_never_overwritten(self):
        kit = Path(__file__).resolve().parent.parent / "packaging/linux/install-host.py"
        write = runpy.run_path(str(kit))["write_guest_limits"]
        expected = dict(cores=4, memory_mib=2048, disk_mib=8192, pids=256, seconds=900)
        private = dict(uid_start=23420, slots=2, kernel_sha256="ignored",
                       limits=dict(expected, transfer_mib=4096, min_free_mib=1024))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "host-limits.json"
            write(path, private)
            self.assertEqual(json.loads(path.read_text()), expected)
            self.assertEqual(path.stat().st_mode & 0o777, 0o444)
            with self.assertRaises(FileExistsError):
                write(path, dict(private, limits=dict(expected, disk_mib=65536)))
            self.assertEqual(json.loads(path.read_text()), expected)


if __name__ == "__main__":
    unittest.main()
