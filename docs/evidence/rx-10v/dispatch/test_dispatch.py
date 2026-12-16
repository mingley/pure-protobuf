"""Run against the two archived native cohorts without a live server."""
from copy import deepcopy
import gzip
import json
import unittest

import dispatch as d


def archive(name):
    with gzip.open(d.HERE/f"{name}.gz", "rt") as f:
        return json.load(f)


class Dispatch(unittest.TestCase):
    def test_saved_cohorts(self):
        for name, total, half, overlap, fresh, other in (
            ("results", 73, 71, 68, 73, 8), ("repeat", 48, 40, 42, 45, 7)
        ):
            groups = d.replay(archive(name), *d.anchors(name))
            waiting, late = groups["deferred"], groups["after read"]
            self.assertEqual((len(waiting), len(late)), (total, 9))
            self.assertTrue(all(r["sibling_cpu"] > 0 for r in waiting))
            self.assertEqual(sum(r["first_half"] and r["final_half"] for r in waiting), half)
            self.assertEqual(sum(r["final_tail"] for r in waiting), overlap)
            self.assertEqual(sum(r["completed"] > 0 for r in waiting), fresh)
            self.assertTrue(all(r["first_half"] and r["final_half"] for r in late))
            self.assertEqual(sum(r["final_tail"] for r in late), other)

    def test_clock_ownership_and_no_double_count(self):
        turns = [[1, 10, 6, 0], [12, 20, 7, 9], [22, 60, 6, 5]]
        siblings = [[19, 11, 40], [21, 13, 53]]
        call = dict(poll_end=8, dispatch=65)
        rows = [[19, 26, 10, 7, 42], [21, 44, 7, 9, 60]]
        self.assertEqual(d.work(call, [turns, siblings], rows), (17, 1))
        self.assertFalse(d.on_worker(turns, 2, 8))  # Original poll.
        self.assertFalse(d.on_worker(turns, 13, 18))  # Migrated poll.
        for column, bad in [(0, 19), (1, 39), (2, 14), (2, True), (3, 14), (4, 51)]:
            changed = deepcopy(rows)
            changed[1][column] = bad
            with self.assertRaises(ValueError):
                d.work(call, [turns, siblings], changed)

    def test_reject_wrong_source_launch_stream_or_clock(self):
        sources = d.anchors("results")
        data = archive("results")
        with self.assertRaises(ValueError):
            d.replay(dict(data, anchor=""), *sources)
        for mutate in (
            lambda launch: launch.__setitem__(0, 1),
            lambda launch: launch[1].reverse(),
            lambda launch: launch[2].pop(),
            lambda launch: launch[2][0].__setitem__(0, 1),
            lambda launch: launch[2][0].__setitem__(2, 0),
        ):
            changed = deepcopy(data)
            mutate(changed["launches"][0])
            with self.assertRaises(ValueError):
                d.replay(changed, *sources)


if __name__ == "__main__":
    unittest.main()
