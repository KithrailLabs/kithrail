"""Read-only acceptance test for the local Kithrail exercise."""
import itertools
import unittest

from boarding import can_board


class BoardingTests(unittest.TestCase):
    def test_boarding_combinations(self):
        stations = ("Alder", "Birch")
        flags = (False, True)
        seats = (-1, 0, 1, 6)
        cases = itertools.product(stations, stations, flags, flags, seats)
        for train, passenger, stopped, doors, available in cases:
            with self.subTest(train=train, passenger=passenger, stopped=stopped,
                              doors_open=doors, seats_free=available):
                actual = can_board(train, passenger, stopped, doors, available)
                expected = train == passenger and stopped and doors and available > 0
                self.assertIs(actual, expected)


if __name__ == "__main__":
    unittest.main()
