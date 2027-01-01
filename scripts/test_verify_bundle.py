"""No real application programs, credentials or signing identities are used."""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import runpy
import tempfile
import unittest
from types import SimpleNamespace

import verify_bundle as receipt


def put(root, name, data=b"fixture", mode=0o644):
    path = root / name
    path.parent.mkdir(mode=0o755, parents=True, exist_ok=True)
    path.write_bytes(data)
    path.chmod(mode)
    return path


def linux_program(arch):
    machine = {"aarch64": 183, "x86_64": 62}[arch]
    return b"\x7fELF\x02\x01\x01"+bytes(9)+b"\x03\x00"+machine.to_bytes(2, "little")+bytes(44)


def linux_kernel(arch):
    if arch == "aarch64":
        return bytes(24)+b"\x0a"+bytes(31)+b"ARMd"+bytes(4)
    return linux_program(arch)


def example(base, *, mac=False, tools=False, arch="x86_64", desktop=False):
    source, bundle, record = base/"src", base/"kit", base/"receipt"
    resources = bundle/("Contents/Resources/kithrail" if mac else "share/kithrail")
    programs = bundle/("Contents/MacOS" if mac else "bin")
    image = resources/"image"
    put(source, "Cargo.toml", f'[workspace.package]\nversion="{receipt.package.VERSION}"\n'.encode())
    for name in receipt.package.reference_files():
        content = (receipt.ROOT/name).read_bytes()
        put(source, name, content)
        put(resources, name, content)
    for key, name in receipt.SOURCE_LOCKS.items():
        if (not mac and "candle-core" in key) or (not tools and key in {"devkit-lock.json", "display-lock.json"}):
            continue
        data = (receipt.ROOT/name).read_bytes()
        put(source, name, data)
        put(resources, key, data)
    for name in receipt.LICENSES - {"runtime-Cargo.lock", "models-Cargo.lock"}:
        put(resources/"licenses", name)
    if mac:
        arch = "aarch64"
    program = b"fixture" if mac else linux_program(arch)
    for name in receipt.PROGRAMS:
        put(programs, name, program, mode=0o755)
    if mac:
        config = receipt.package.APPLE_CONFIG
        put(source, config, (receipt.ROOT / config).read_bytes())
        put(bundle, "Contents/Info.plist", plistlib.dumps({
            "CFBundleIdentifier":"com.kithraillabs.kithrail",
            "CFBundleExecutable":"Kithrail",
            "CFBundleShortVersionString":receipt.package.VERSION,
            "CFBundleVersion":receipt.package.apple_build(),
        }))
        put(bundle, "Contents/Resources/Kithrail.icns")
        put(bundle, "Contents/_CodeSignature/CodeResources")
        put(programs, "Kithrail", mode=0o755)
    else:
        if desktop:
            put(programs, "kithrail-desktop", program, mode=0o755)
        for name in receipt.LINUX_HOST:
            put(source, "packaging/linux/"+name, (receipt.ROOT/"packaging/linux"/name).read_bytes())
    if mac or desktop:
        for name in receipt.UI_LICENSES:
            put(resources/"licenses", name)
    put(resources, "local-backend", b"cpu\n")
    sha = receipt.digest(b"fixture")
    kernel = b"fixture" if mac else linux_kernel(arch)
    put(image, "kernel", kernel)
    put(image, "initramfs.gz")
    manifest = {"arch":arch, "version":1, "source_layer":1,
                "protected_inputs":1, "kernel_sha256":receipt.digest(kernel), "initrd_sha256":sha, "tools_sha256":None}
    if tools:
        chains = {name:"test" for name in ("bash", "cc", "git", "make", "openssl-static",
                                            "python3", "rust", "display")}
        files = {}
        for name in receipt.TOOL_LICENSES:
            files["share/licenses/"+name] = {"sha256":sha}
            put(resources/"licenses/tools", name)
        lock = receipt.encode(dict(arch=manifest["arch"], version=1, toolchains=chains, files=files))
        put(resources, "tools.lock", lock)
        put(image, "tools.ext4")
        manifest.update(toolchains=chains, tools_sha256=sha, tool_lock_sha256=receipt.digest(lock))
    put(image, "image.json", receipt.encode(manifest))
    if not mac:
        receipt.package.linux_kit(bundle, resources, SimpleNamespace(headless=not desktop), arch)
    return source, bundle, record


@unittest.skipUnless(os.name == "posix", "Unix package layouts")
class PrivateBundle(unittest.TestCase):
    def test_mac_build_counter_is_checked_before_pinning(self):
        with tempfile.TemporaryDirectory() as directory:
            source, bundle, path = example(Path(directory), mac=True)
            plist = bundle/"Contents/Info.plist"
            data = plistlib.loads(plist.read_bytes())
            current = data.pop("CFBundleVersion")
            self.assertGreater(int(current), 15)
            for wrong in (None, str(int(current) - 1), int(current), "0"):
                with self.subTest(wrong=wrong):
                    info = data.copy()
                    if wrong is not None:
                        info["CFBundleVersion"] = wrong
                    plist.write_bytes(plistlib.dumps(info))
                    with self.assertRaisesRegex(ValueError, "build counter"):
                        receipt.create(bundle, path, source)
                    self.assertFalse(path.exists())
            plist.write_bytes(plistlib.dumps(dict(data, CFBundleVersion=current)))
            put(source, receipt.package.APPLE_CONFIG, b"{}")
            with self.assertRaisesRegex(ValueError, "Desktop configuration"):
                receipt.create(bundle, path, source)
            self.assertFalse(path.exists())

    def test_linux_packages_use_one_architecture_from_guest_to_host(self):
        for arch in ("x86_64", "aarch64"):
            for desktop in (False, True):
                with self.subTest(arch=arch, desktop=desktop), tempfile.TemporaryDirectory() as directory:
                    root = Path(directory)
                    source, bundle, path = example(root, arch=arch, tools=desktop, desktop=desktop)
                    if arch == "x86_64" and desktop:
                        put(bundle, "share/kithrail/local-backend", b"cuda\n")
                    result = receipt.create(bundle, path, source)
                    self.assertEqual(result["profile"]["target"], "linux-"+arch)
                    self.assertEqual(result["profile"]["headless"], not desktop)
                    receipt.verify(bundle, path, result["receipt_sha256"], source)
                    # Exercise the packaged helper's read-only payload check. No installation.
                    host = runpy.run_path(str(bundle/"host/install-host.py"))
                    args = SimpleNamespace(cores=2, memory_mib=1024, disk_mib=512, pids=128,
                                           seconds=600, slots=2, uid_start=33333)
                    for name in ("firecracker", "jailer"):
                        program = put(root, name, linux_program(arch), 0o755)
                        setattr(args, name, program)
                        setattr(args, name+"_sha256", receipt.digest(program.read_bytes()))
                    self.assertEqual(host["payloads"](args)[2], arch)
                    wrong = linux_program("x86_64" if arch == "aarch64" else "aarch64")
                    for name in ("firecracker", "jailer"):
                        getattr(args, name).write_bytes(wrong)
                        setattr(args, name+"_sha256", receipt.digest(wrong))
                        with self.assertRaisesRegex(ValueError, "ELF64"):
                            host["payloads"](args)
                        getattr(args, name).write_bytes(linux_program(arch))
                        setattr(args, name+"_sha256", receipt.digest(linux_program(arch)))
                    put(bundle, "host/kithrail-vm", wrong, 0o755)
                    with self.assertRaisesRegex(ValueError, "ELF64"):
                        host["payloads"](args)

    def test_transfer_kit_does_not_silently_switch_architectures(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            resources = root/"share/kithrail"
            put(resources, "image/image.json", receipt.encode({"arch": "aarch64"}))
            with self.assertRaisesRegex(ValueError, "architectures differ"):
                receipt.package.linux_kit(root, resources, SimpleNamespace(headless=True))
            self.assertFalse((root/"host").exists())

    def test_linux_receipt_rejects_different_programs_backend_or_kernel_before_pinning(self):
        for change in ("kithraild", "kithrail-model", "kithrail-vm", "kithrail-desktop",
                       "cuda", "x86-kernel", "64k-kernel", "unknown", "wrong-manifest", "wrong-lock"):
            with self.subTest(change=change), tempfile.TemporaryDirectory() as directory:
                source, bundle, path = example(Path(directory), arch="aarch64", desktop=True, tools=True)
                image = bundle/"host/image"
                manifest = json.loads((image/"image.json").read_bytes())
                if change.startswith("kithrail"):
                    put(bundle/"bin", change, linux_program("x86_64"), 0o755)
                    if change == "kithrail-vm":
                        put(bundle/"host", change, linux_program("x86_64"), 0o755)
                elif change == "cuda":
                    put(bundle, "share/kithrail/local-backend", b"cuda\n")
                elif change in ("x86-kernel", "64k-kernel"):
                    kernel = bytearray(linux_kernel("x86_64" if change == "x86-kernel" else "aarch64"))
                    if change == "64k-kernel":
                        kernel[24] = 6
                    put(image, "kernel", kernel)
                    manifest["kernel_sha256"] = receipt.digest(kernel)
                elif change == "wrong-lock":
                    lock = json.loads((bundle/"share/kithrail/tools.lock").read_bytes())
                    data = receipt.encode(dict(lock, arch="x86_64"))
                    put(bundle, "share/kithrail/tools.lock", data)
                    manifest["tool_lock_sha256"] = receipt.digest(data)
                else:
                    manifest["arch"] = "riscv64" if change == "unknown" else "x86_64"
                put(image, "image.json", receipt.encode(manifest))
                with self.assertRaises(ValueError):
                    receipt.create(bundle, path, source)
                self.assertFalse(path.exists())

    def test_pin_is_external_and_receipt_is_private(self):
        for mac in (False, True):
            with self.subTest(mac=mac), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                source, bundle, path = example(root, mac=mac, tools=mac)
                result = receipt.create(bundle, path, source)
                pin = result["receipt_sha256"]
                self.assertEqual(pin, hashlib.sha256(path.read_bytes()).hexdigest())
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                self.assertNotIn(str(root), path.read_text())
                with self.assertRaisesRegex(ValueError, "new receipt"):
                    receipt.create(bundle, path, source)
                with self.assertRaisesRegex(ValueError, "independent pin"):
                    receipt.verify(bundle, path, "0"*64)
                verified = receipt.verify(bundle, path, pin, source)
                self.assertTrue(verified["source_checked"])
                self.assertFalse(verified["publisher_authenticated"])
                self.assertFalse(receipt.verify(bundle, path, pin)["source_checked"])
                put(source, "README.md", b"changed")
                with self.assertRaisesRegex(ValueError, "Source differs"):
                    receipt.verify(bundle, path, pin, source)
                data = json.loads(path.read_text())
                data["source"]["files"] += 1
                path.write_bytes(receipt.encode(data))
                with self.assertRaisesRegex(ValueError, "independent pin"):
                    receipt.verify(bundle, path, pin)

    def test_executable_modes_extra_files_and_aliases_are_rejected(self):
        for mode in (0o104755, 0o102755, 0o101755, 0o100775):
            with self.assertRaisesRegex(ValueError, "permission"):
                receipt.entry(SimpleNamespace(st_mode=mode, st_nlink=1),False)
        for change in ("mode", "changed", "extra", "hardlink", "symlink", "directory", "empty"):
            with self.subTest(change=change), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                source, bundle, path = example(root)
                pin = receipt.create(bundle, path, source)["receipt_sha256"]
                exe = bundle/"bin/kithraild"
                if change == "mode":
                    exe.chmod(0o700)
                elif change == "changed":
                    exe.write_bytes(b"changed")
                elif change == "extra":
                    put(bundle, "share/kithrail/auth.json", b"fixture")
                elif change == "hardlink":
                    os.link(exe, root/"duplicate")
                elif change == "symlink":
                    exe.unlink()
                    exe.symlink_to(put(root, "outside"))
                elif change == "directory":
                    (bundle/"folder").symlink_to(source, target_is_directory=True)
                else:
                    (bundle/"empty").mkdir()
                with self.assertRaises(ValueError):
                    receipt.verify(bundle, path, pin)

    def test_bad_guest_model_or_lock_cannot_receive_a_receipt(self):
        for relative in ("host/image/kernel", "share/kithrail/catalog.json", "share/kithrail/licenses/runtime-Cargo.lock",
                         "share/kithrail/models/Qwen3-0.6B-Q8_0.gguf", "share/kithrail/scripts/soak.py"):
            with self.subTest(name=relative), tempfile.TemporaryDirectory() as directory:
                source, bundle, path = example(Path(directory))
                put(bundle, relative, b"unexpected")
                with self.assertRaises(ValueError):
                    receipt.create(bundle, path, source)
                self.assertFalse(path.exists())

    def test_refuses_a_dirty_export_or_recursive_destination(self):
        with tempfile.TemporaryDirectory() as directory:
            source, bundle, path = example(Path(directory))
            for tree in (bundle, source):
                with self.assertRaisesRegex(ValueError, "outside"):
                    receipt.create(bundle, tree/"out", source)
                self.assertFalse((tree/"out").exists())
            put(source, ".env")
            with self.assertRaises(ValueError):
                receipt.create(bundle, path, source)
            self.assertFalse(path.exists())
