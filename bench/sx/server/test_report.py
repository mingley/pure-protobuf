"""Tests for the call reporter. Times below are synthetic."""
import itertools
import json
import unittest

from report import ALL_PEERS, KINDS, LOADS, PEERS, TRANSPORTS, read, report


def make_rows(peers=PEERS):
    for t, load, kind, peer in itertools.product(TRANSPORTS, LOADS, KINDS, peers):
        for rep, rate in enumerate((300, 100, 200, 40), start=1):
            rate *= 2 if peer == "pbrs" else 1
            seconds = 3 if rep == 4 else 5
            r = dict(impl=peer, cores="1", kind=kind, transport=t, load=load,
                     calls=rate * seconds, seconds=seconds, errors=0, calls_per_s=rate,
                     rep=str(rep), p50_us=1, p99_us=10 + rep, p999_us=20,
                     in_flight=1 if load == "pingpong" else 128, server_cpu_s=rate * seconds * rep / 1e6,
                     loadgen_cpu_s=1, server_hwm_kb=1000, server_cpu_us_per_call=rep)
            r["pass"] = "time"
            if rep == 4:
                r.update({"pass": "alloc", "rep": "1", "allocs_per_call": 1, "alloc_bytes_per_call": 8})
            yield r


def compare(inputs):
    return list(report(read(map(json.dumps, inputs)), ["1"]))


class CallResults(unittest.TestCase):
    def test_full_uses_fastest_median_but_checks_every_peer_for_wins(self):
        data = list(make_rows(ALL_PEERS))
        for r in data:
            if r["pass"] == "alloc":
                if r["impl"] == "sx":
                    r.update(allocs_per_call=0, alloc_bytes_per_call=0)
                continue
            # SX leads the peers by median. Go ties pbrs in rep 1 and C++ wins rep 2.
            rate = {("go", "1"): 600, ("cpp-cq", "2"): 250,
                    ("sx", "3"): 350}.get((r["impl"], r["rep"]))
            if rate:
                r.update(calls_per_s=rate, calls=rate * 5,
                         server_cpu_s=rate * 5 * r["server_cpu_us_per_call"] / 1e6)
        rows = read(map(json.dumps, data))
        self.assertEqual(len(rows), 192)
        for _, _, best, ratio, wins in report(rows, ["1"], ALL_PEERS):
            self.assertEqual((best["impl"], best["rep"], ratio, wins), ("sx", "1", 4 / 3, 1))
        for cores, peers in [(["1"], PEERS), (["1", "4"], ALL_PEERS)]:
            with self.assertRaises(ValueError):
                list(report(rows, cores, peers))
        with self.assertRaises(ValueError):
            list(report(read(map(json.dumps, data[:-1])), ["1"], ALL_PEERS))
        for value in (-1, float("nan"), None, False):
            with self.subTest(value=value), self.assertRaises(ValueError):
                read(map(json.dumps, [{**data[-1], "allocs_per_call": value}]))

    def test_use_the_entire_middle_throughput_run(self):
        results = compare(reversed(list(make_rows())))
        self.assertEqual(len(results), 8)
        for _, native, tonic, ratio, wins in results:
            self.assertEqual((native["calls_per_s"], tonic["calls_per_s"]), (400, 200))
            self.assertEqual((native["p99_us"], tonic["server_cpu_us_per_call"]), (13, 3))
            self.assertEqual((ratio, wins), (2, 3))

    def test_incomplete_or_mixed(self):
        data = list(make_rows())
        for bad in (data[:-1], data[1:], data + data[:1], []):
            with self.assertRaises(ValueError):
                compare(bad)
        with self.assertRaises(ValueError):
            list(report(read(map(json.dumps, data)), ["1", "4"]))

    def test_unusable_samples(self):
        data = list(make_rows())
        for k, v in [("calls", 0), ("errors", 1), ("client", "sx"), ("seconds", 1),
                     ("calls_per_s", 900), ("server_cpu_us_per_call", 2), ("impl", "cpp-sync"),
                     ("allocs_per_call", 1), ("errors", False), ("in_flight", True),
                     ("in_flight", 16), ("p99_us", 21), ("server_cpu_s", float("nan"))]:
            with self.subTest(k=k), self.assertRaises(ValueError):
                compare([{**data[0], k: v}, *data[1:]])


if __name__ == "__main__":
    unittest.main()
