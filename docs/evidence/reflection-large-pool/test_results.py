"""Exercise the checked-in measurements and guard against mixing denominators."""
from copy import deepcopy
import unittest
import results as r


class Replay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = r.m.load(r.HERE / "pools.json.gz")
        cls.rows = list(r.pools(cls.data))

    def test_mixed_inputs(self):
        mixed = list(r.mixed(r.m.load(r.HERE / "mixed.json.gz")))
        self.assertEqual(len(mixed), 20 * 6 * 4)
        self.assertEqual(len(self.rows), 2184)

    def test_clean_rebuild(self):
        fresh = r.HERE / "rebuild"
        repeated = r.m.load(fresh / "pools.json.gz")
        self.assertEqual(len(list(r.pools(repeated))), len(self.rows))
        self.assertEqual((r.HERE / "layout.csv").read_bytes(), (fresh / "layout.csv").read_bytes())
        for arm, sizes in self.data["readings"].items():
            for width, record in sizes.items():
                self.assertEqual(record["alloc"], repeated["readings"][arm][width]["alloc"])
        for data in (self.data, repeated):
            values = data["readings"]
            current = values["file.current"]["4096"]["cost"]["4096.random"]
            tree = values["file.tree"]["4096"]["cost"]["4096.random"]
            self.assertGreater(tree, 1.01 * current)
        self.assertEqual(r.m.load(r.HERE / "mixed.json.gz")["cost"],
                         r.m.load(fresh / "mixed.json.gz")["cost"])

    def test_no_setup_charge_on_warm_read(self):
        key = ("4", 1, "file.current", "4096")
        group = {row[4:6]: row[6:] for row in self.rows if row[:4] == key}
        self.assertEqual(group[0, "setup"][3], 21698356)
        self.assertEqual(group[64, "random"][1:4], (2, 728, 21733684))
        self.assertEqual(group[4096, "ordered"][3], 23959348)
        self.assertEqual(group[4096, "random"][3], group[4096, "first"][3])

    def test_incremental_cold_cohort(self):
        data = deepcopy(self.data)
        # Six additional types are touched when the active set grows from two to eight.
        data["readings"]["file.current"]["64"]["cost"]["8.first"] = 60
        row, = (a for a in r.pools(data) if a[:6] == ("4", 1, "file.current", "64", 8, "first"))
        self.assertEqual(row[6], 10)

    def test_rejects_wrong_worker_count(self):
        data = deepcopy(self.data)
        data["trials"][0]["blocks"][0]["4"]["file.tree"]["64"]["64.random"][0] = 16384
        with self.assertRaises(AssertionError):
            list(r.pools(data))

    def test_rejects_unmatched_order(self):
        data = deepcopy(self.data)
        del data["readings"]["peer.current"]["4096"]["cost"]["64.reverse"]
        with self.assertRaises(AssertionError):
            list(r.pools(data))


if __name__ == "__main__":
    unittest.main()
