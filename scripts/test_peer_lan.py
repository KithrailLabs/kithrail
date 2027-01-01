"""Check the trusted peer appliance before starting a hypervisor."""
from pathlib import Path
import socket
import tempfile
import time
import unittest
from unittest.mock import Mock, call, patch

from lan_appliance import Peer, guest_args, trusted_elf
from lan_switch import Switch
from verify_peer_lan import converge


class PeerLab(unittest.TestCase):
    @patch("lan_appliance.time.sleep")
    @patch("lan_appliance.time.monotonic", side_effect=[0, .5, .7])
    def test_one_missed_interrupt_requires_guest_confirmation(self, _clock, _sleep):
        node = Peer.__new__(Peer)
        node.switch = None
        node.link_retries = 0
        node.counters = Mock(side_effect=[{"carrier": value} for value in (1, 1, 0)])
        node._set_link = Mock()
        node.link(False)
        self.assertEqual(node.link_retries, 1)
        self.assertEqual(node._set_link.call_args_list, [call(False), call(True), call(False)])

    def test_missing_or_late_interrupt_fails_even_when_monitor_accepts(self):
        for value in (0, 1):
            node = Peer.__new__(Peer)
            node.switch = None
            node.link_retries = 0
            node.counters = Mock(side_effect=[{"carrier": 0}, {"carrier": value}])
            node._set_link = Mock()
            with patch("lan_appliance.time.monotonic", side_effect=[0, 3.1]), self.assertRaisesRegex(
                    ValueError, "did not observe"):
                node.link(True)

    @patch("verify_peer_lan.time.monotonic", side_effect=[100, 161])
    @patch("verify_peer_lan.snapshot", return_value=dict(
        view=dict(paused=False, conflicts=[]), decision_count=1, decision_digest="same"))
    def test_late_results_cannot_pass_recovery(self, _snapshot, _clock):
        with self.assertRaisesRegex(RuntimeError, "Expected 1 decisions"):
            converge([Mock(index=0), Mock(index=1)], "project", 1)

    @patch("lan_appliance.shutil.which", return_value="qemu")
    def test_only_private_unix_links_connect_the_three_trusted_peers(self, _which):
        for arch in ("aarch64", "x86_64"):
            with patch("lan_appliance.ARCH", arch):
                for index in range(3):
                    args = guest_args(index, arch)
                    for flag in ("-drive", "-blockdev", "-fsdev", "-virtfs", "-nic", "-net", "-hda"):
                        self.assertNotIn(flag, args)
                    self.assertIn("-nodefaults", args)
                    backends = [args[n+1] for n, arg in enumerate(args) if arg == "-netdev"]
                    streams = [line for line in backends if line.startswith("stream,")]
                    self.assertTrue(all(line.startswith(("hubport,", "stream,")) for line in backends))
                    role = "on" if index == 0 else "off"
                    wires = (1, 2) if index == 0 else (index,)
                    self.assertEqual(streams, [
                        f"stream,id=wire{i},server={role},addr.type=unix,addr.path=link{i}"
                        for i in wires
                    ])
                    self.assertEqual(args[args.index("-qmp") + 1], f"unix:monitor{index},server=on,wait=off")
                    self.assertIn("virtserialport,chardev=control,name=lab-control,nr=1", args)
                with self.assertRaises(ValueError):
                    guest_args(3, arch)

    @patch("lan_appliance.shutil.which", side_effect=lambda name: name)
    @patch("lan_appliance.ARCH", "aarch64")
    def test_mixed_trial_emulates_only_the_last_peer(self, _which):
        native = guest_args(1, "aarch64")
        self.assertEqual(native[native.index("-cpu")+1], "host")
        self.assertIn("aarch64/boot.gz", native)
        last = guest_args(2, "x86_64")
        self.assertEqual(last[0], "qemu-system-x86_64")
        self.assertEqual(last[last.index("-accel")+1], "tcg")
        self.assertIn("x86_64/boot.gz", last)
        self.assertNotIn("aarch64/vmlinuz", last)
        with self.assertRaises(ValueError):
            guest_args(0, "x86_64")
        with self.assertRaises(ValueError):
            guest_args(2, "../other")

    @patch("lan_appliance.shutil.which", return_value="qemu")
    @patch("lan_appliance.ARCH", "aarch64")
    def test_mixed_guest_has_one_translated_cpu_and_only_a_private_wire(self, _which):
        for external in (True, False):
            args = guest_args(2, "x86_64", external_switch=external)
            self.assertEqual(args[args.index("-machine")+1], "q35")
            self.assertEqual(args[args.index("-smp")+1], "1")
            for flag in ("-no-user-config", "-nodefaults", "virtio-serial-pci", "virtio-rng-pci"):
                self.assertIn(flag, args)
            self.assertEqual([args[i+1] for i, arg in enumerate(args) if arg == "-netdev"], [
                "stream,id=wire,server=off,addr.type=unix,addr.path=link2" if external else
                "stream,id=wire2,server=off,addr.type=unix,addr.path=link2"
            ])
            self.assertEqual(sum(s.startswith("virtio-net-pci,netdev=") for s in args), 1)
            for flag in ("-nic", "-net", "-drive", "-virtfs", "-fsdev", "-blockdev"):
                self.assertNotIn(flag, args)
        with patch("lan_appliance.ARCH", "x86_64"):
            native = guest_args(2, "x86_64")
            self.assertTrue(native[native.index("-machine")+1].startswith("microvm,"))
            self.assertEqual(native[native.index("-smp")+1], "2")
            self.assertIn("virtio-serial-device", native)

    @patch("lan_appliance.shutil.which", return_value="qemu")
    def test_partition_uses_one_private_stream_per_guest_without_a_monitor(self, _which):
        with patch("lan_appliance.ARCH", "aarch64"):
            for index in range(3):
                args = guest_args(index, "aarch64", external_switch=True)
                self.assertEqual([args[n + 1] for n, flag in enumerate(args) if flag == "-netdev"], [
                    f"stream,id=wire,server=off,addr.type=unix,addr.path=link{index}"
                ])
                for flag in ("-drive", "-fsdev", "-virtfs", "-nic", "-net", "-qmp", "-hda"):
                    self.assertNotIn(flag, args)

    def test_partition_counts_real_drops_and_preserves_other_traffic(self):
        with tempfile.TemporaryDirectory() as tmp:
            switch = Switch(Path(tmp))
            ports = []
            try:
                for i in range(3):
                    port = socket.socket(socket.AF_UNIX)
                    ports.append(port)
                    port.settimeout(3)
                    port.connect(str(Path(tmp) / f"link{i}"))
                switch.start()

                def packet(target):
                    payload = switch.addresses[target] + bytes(6) + b"\x08\x00" + bytes(60)
                    return len(payload).to_bytes(4, "big") + payload

                switch.link(0, False)
                with self.assertRaisesRegex(ValueError, "No traffic"):
                    switch.link(0, True)
                with self.assertRaisesRegex(ValueError, "already isolated"):
                    switch.link(1, False)
                ports[0].sendall(packet(1))
                # Split the first length prefix and coalesce the next two packets.
                data = packet(0) + packet(2) * 2
                ports[1].sendall(data[:2])
                ports[1].sendall(data[2:])
                with ports[2].makefile("rb") as wire:
                    self.assertEqual(wire.read(len(packet(2)) * 2), packet(2) * 2)
                limit = time.monotonic() + 3
                while switch.outgoing == 0 and time.monotonic() < limit:
                    time.sleep(.005)
                switch.link(0, True)
                self.assertEqual(switch.result(), dict(partitions=1, incoming_drops=1, outgoing_drops=1))
                # The previous lost frames must never be released on reconnect.
                ports[0].sendall(packet(1)[:-1] + b"x")
                with ports[1].makefile("rb") as wire:
                    self.assertEqual(wire.read(len(packet(1))), packet(1)[:-1] + b"x")
            finally:
                switch.close()
                for port in ports:
                    port.close()

    def test_mismatched_platform_is_rejected_before_boot(self):
        with tempfile.TemporaryDirectory() as work:
            path = Path(work) / "daemon"
            path.write_bytes(b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00")
            with self.assertRaises(ValueError):
                trusted_elf(path, "aarch64")
            path.write_bytes(b"not an executable")
            with self.assertRaises(ValueError):
                trusted_elf(path, "x86_64")


if __name__ == "__main__":
    unittest.main()
