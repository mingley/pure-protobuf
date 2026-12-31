"""Checks the inputs and tables of the kernel benchmark without building it."""
import random
import sys
import unittest
from collections import Counter
from pathlib import Path
from runpy import run_path

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
driver = run_path(str(ROOT / "bench/kernel/compare.py"))
tables = run_path(str(ROOT / "bench/tables.py"))


class Inputs(unittest.TestCase):
    def test_varint(self):
        self.assertEqual([driver["varint"](n) for n in (0, 127, 128, 300)], [b"\0", b"\x7f", b"\x80\1", b"\xac\2"])

    def test_split_returns_every_byte(self):
        for *_, path in driver["fixtures"]():
            wire = path.read_bytes()
            self.assertEqual(b"".join(whole for *_, whole in driver["split"](wire)), wire)

    def test_split_reads_a_group_as_one_field(self):
        group = bytes([0x53, 0x5b, 8, 1, 0x5c, 0x10, 2, 0x54])
        self.assertEqual([(n, kind) for n, kind, *_ in driver["split"](group + b"\x08\x01")], [(10, 3), (1, 0)])

    def test_messages_differ_and_keep_required_fields(self):
        for schema, tier, path in driver["fixtures"]():
            required, children = driver["REQUIRED"].get(schema, ()), driver["CHILDREN"].get(schema, ())
            wire = path.read_bytes()
            made = [driver["vary"](wire, random.Random(seed), required, children) for seed in range(50)]
            self.assertGreater(len(set(made)), 2)
            for message in made:
                numbers = {number for number, *_ in driver["split"](message)}
                self.assertLessEqual(set(required), numbers)

    def test_each_build_runs_in_each_position(self):
        blocks = driver["orders"](list("abcdefg"), random.Random(1))
        self.assertEqual(len(blocks), 14)
        for position in zip(*blocks):
            self.assertEqual(set(Counter(position).values()), {2})


class BestBuild(unittest.TestCase):
    def test_median_of_blocks_decides(self):
        # One quick sample does not make "upb-fast" the best build.
        runs = [{"current": 10, "upb-fast": old, "upb-main": 15, "upb-reuse": 2, "google": 1} for old in (20, 5, 20)]
        builds = tables["own_arenas"](["upb-fast", "upb-main", "upb-reuse", "google"])
        self.assertEqual(tables["best_build"](dict(enumerate(runs)), builds), ("upb-main", 1.5))


if __name__ == "__main__":
    unittest.main()
