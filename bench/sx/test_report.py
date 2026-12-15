import json
import unittest

from report import REPS, SIZES, cells, compare, read


def samples(mode):
    return [dict(shape=shape, impl=peer, op=op, rep=rep, bytes=SIZES[shape], n=2, min_ns=1,
                 ns=10 if peer == "pbrs" else 20)
            for shape, op, peers in cells(mode) for peer in peers for rep in REPS]


class Reports(unittest.TestCase):
    def test_complete(self):
        for mode, count in [("rust", 60), ("full", 285), ("packed", 12)]:
            data = samples(mode)
            self.assertEqual(len(data), count)
            result = list(compare(read(map(json.dumps, reversed(data)), mode), mode))
            self.assertEqual(len(result), 2 if mode == "packed" else 10)
            self.assertTrue(all(r[-1] == 3 for r in result))

    def test_fastest_peer_can_change_between_repeats(self):
        data = samples("full")
        for row in data:
            if row["impl"] == "sx":
                row["ns"] = 15
            elif row["impl"] == "upb-alias" and row["rep"] == "1":
                row["ns"] = 7
        result = list(compare(read(map(json.dumps, data), "full"), "full"))
        self.assertEqual(result[0], ("small", "decode", 10, "sx", 15, 2))
        self.assertEqual(result[1], ("small", "encode", 10, "sx", 15, 3))

    def test_fail_closed(self):
        data = samples("rust")
        for mode, invalid in (("full", data), ("packed", data), ("rust", data[:-1]),
                              ("rust", data + [data[0]])):
            with self.assertRaises(ValueError):
                read(map(json.dumps, invalid), mode)
        for key, value in [("bytes", 20), ("n", 0), ("ns", float("nan")),
                           ("min_ns", 15), ("rep", "4"), ("impl", "sx")]:
            invalid = [{**data[0], key: value}, *data[1:]]
            with self.assertRaises(ValueError):
                read(map(json.dumps, invalid), "rust")


if __name__ == "__main__":
    unittest.main()
