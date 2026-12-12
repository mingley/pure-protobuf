"""Run with Python alone. No sockets or third-party clients needed."""
from copy import deepcopy
import json
import unittest

import upload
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


class UploadTests(unittest.TestCase):
    def setUp(self):
        self.rows = [json.loads(line) for line in upload.ARCHIVE.read_text().splitlines()]

    def test_only_uncommitted_policy_calls_may_retry(self):
        won = next(r for r in self.rows if r["peer"] == "grpc-go" and r["status"] == "OK")
        upload.check(won, archived=True)
        for row in [dict(won, policy=False), dict(won, reply=None), dict(won, write="eof")]:
            with self.assertRaises(AssertionError):
                upload.check(row)
        committed = deepcopy(won)
        committed["failure"] = "headers"
        committed["attempts"][0]["trace"].insert(0, "headers")
        with self.assertRaises(AssertionError):
            upload.check(committed)

    def test_idle_window_has_ordered_markers_and_an_actual_pause(self):
        row = json.loads(upload.IDLE.read_text().splitlines()[0])
        upload.check(row)
        ns = row["idle_ns"]
        for invalid in [dict(ns, release_c=1), dict(ns, prefix_read=ns["replacement"] - 1)]:
            with self.assertRaises(AssertionError):
                upload.check(dict(row, idle_ns=invalid))

    def test_write_acceptance_cannot_substitute_for_a_response(self):
        row = next(r for r in self.rows if r["peer"] == "native" and r["write"] == "accepted")
        upload.check(row, archived=True)
        with self.assertRaises(AssertionError):
            upload.check(dict(row, status="OK", reply="ok"))


if __name__ == "__main__":
    unittest.main()
