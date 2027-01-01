import unittest
from unittest.mock import Mock

from verify_snapshot import MIB, measured, set_meter


class SnapshotMeter(unittest.TestCase):
    def test_counters_are_bound_to_the_active_budget(self):
        debit = 8 * MIB + 250
        def read(amount, remaining, limit):
            return measured(dict(physical_limits=dict(
                limits=dict(peer_mib_per_minute=limit),
                payload_bytes=amount, payload_remaining=remaining)), 10)
        self.assertEqual(read(debit, 10*MIB-debit, 10), debit)
        for entry in ((debit, 10*MIB, 10), (debit, 10*MIB-debit, 11), (11*MIB, -MIB, 10)):
            with self.subTest(entry=entry), self.assertRaises(RuntimeError):
                read(*entry)

    def test_change_must_reject_a_stale_preview(self):
        initial = dict(expected="old", limits=dict(power=None, peer_mib_per_minute=None))
        changed = dict(expected="new", limits=dict(power=None, peer_mib_per_minute=10))
        node = Mock()
        node.rpc.side_effect = [initial, changed, RuntimeError("physical limits changed")]
        self.assertEqual(set_meter(node, 10), changed)
        node.rpc.assert_called_with("physical_limits", expected="old", limits=initial["limits"])
        for bad in (initial, RuntimeError("device unavailable")):
            node.rpc.side_effect = [initial, changed, bad]
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                set_meter(node, 10)
