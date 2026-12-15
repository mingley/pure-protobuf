"""Guard the distinctions between a file load, a descriptor copy and a hot lookup."""
from copy import deepcopy
import unittest

import results as r


class Replay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data, cls.controls = r.read(r.HERE)
        cls.other, cls.more = r.read(r.HERE / "rebuild")

    def test_two_fresh_builds(self):
        for data, controls in [(self.data, self.controls), (self.other, self.more)]:
            self.assertEqual(len(list(r.inventory(data))), 655)
            self.assertEqual(len(list(r.rows(data))), 49 * 2 * 2)
            self.assertEqual(len(list(r.parses(controls))), 20 * 2 * 2)
        self.assertEqual(self.data["memory"], self.other["memory"])
        self.assertEqual(self.data["costs"], self.other["costs"])
        for arm, cases in self.controls["cost"].items():
            for case, amounts in cases.items():
                self.assertEqual(amounts[1:], self.more["cost"][arm][case][1:])

    def test_count_children_once_and_apart_from_roots(self):
        copies = [row for row in r.inventory(self.data) if row[0] == "channelz"]
        self.assertEqual(sum(row[1] == "root" for row in copies), 51)
        self.assertEqual(sum(row[1] == "link" for row in copies), 27)
        self.assertEqual(sum(sum(row[4:7]) for row in copies), 406883)
        self.assertEqual(sum(sum(row[7:]) for row in copies), 116203)

    def test_full_bundle_has_no_peer_result(self):
        data = deepcopy(self.data)
        for part in data["memory"]["google"]:
            part["pools"]["peer"] = part["pools"]["file"]
        with self.assertRaises(AssertionError):
            list(r.inventory(data))

    def test_rejects_wrong_extension_even_with_same_count(self):
        data = deepcopy(self.data)
        for part in data["memory"]["legacy"]:
            types = part["pools"]["peer"]["fields"]
            extension = next(e for _, e in types.values() if e)
            extension[0] += 1
        with self.assertRaises(AssertionError):
            list(r.inventory(data))

    def test_rejects_missing_cache_copy(self):
        data = deepcopy(self.data)
        for part in data["memory"]["grpc"]:
            part["pools"]["file"]["first"][3] = 0
        with self.assertRaises(AssertionError):
            list(r.inventory(data))

    def test_rejects_different_key_sets(self):
        data = deepcopy(self.data)
        data["costs"]["channelz"]["flat"]["json"][0] -= 1
        with self.assertRaises(AssertionError):
            list(r.rows(data))

    def test_rejects_missing_collision(self):
        data = deepcopy(self.data)
        del data["trials"]["3"]["blocks"][0]["collision"]["flat"]["collision"]
        with self.assertRaises(AssertionError):
            list(r.rows(data))

    def test_cost_normalization_and_misses(self):
        for s, case, arm, cpu, n, ir, requests, size, *_ in r.rows(self.data):
            self.assertEqual(ir, round(self.data["costs"][s][arm][case][1]/4096, 2))
            if case == "missing-name":
                self.assertEqual((requests, size), (2, 22))
            if s == "channelz" and case == "json":
                self.assertEqual(n, 89)


if __name__ == "__main__":
    unittest.main()
