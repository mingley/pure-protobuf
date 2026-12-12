"""Run with Python alone. No sockets or third-party clients needed."""
from copy import deepcopy
import json
import unittest

from between import ARCHIVE, check, position


class BetweenTests(unittest.TestCase):
    def setUp(self):
        self.rows = [json.loads(line) for line in ARCHIVE.read_text().splitlines()]

    def test_overlap_includes_both_edges(self):
        times = dict(received_b=10, release_c=30, start=25, finish=40)
        self.assertEqual(position(times, "start"), "absent")
        for head, expected in [(29, "after"), (30, "ambiguous"), (35, "ambiguous"), (36, "before")]:
            self.assertEqual(position(dict(times, replacement=head), "start"), expected)
        self.assertEqual(position(dict(times, replacement=36), "finish"), "after")
        with self.assertRaises(AssertionError):
            position(dict(times, start=19), "start")

    def test_replacement_cannot_skip_the_prefix_or_duplicate_a_write(self):
        winning = next(r for r in self.rows if len(r["attempts"]) == 2)
        check(winning)
        for field, value in [
            ("previous", None), ("messages", ["c"]), ("messages", ["a", "c", "b"]),
            ("messages", ["a", "b", "c", "c"]), ("wire", "ab"),
            ("trace", ["c", "headers", "data", "terminal"]),
        ]:
            with self.subTest(field=field, value=value):
                row = deepcopy(winning)
                row["attempts"][1][field] = value
                with self.assertRaises(AssertionError):
                    check(row)

    def test_first_stream_bytes_do_not_prove_handler_receipt(self):
        row = next(r for r in self.rows if r["attempts"][0]["wire"] == "abc")
        check(row)
        row["attempts"][0]["messages"].append("c")
        with self.assertRaises(AssertionError):
            check(row)


if __name__ == "__main__":
    unittest.main()
