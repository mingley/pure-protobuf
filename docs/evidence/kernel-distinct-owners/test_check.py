"""Exercise the attribution reader against the actual unique-value profile."""
import gzip
import re
import unittest

from check import HERE, costs, group


class Attribution(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        path = HERE / "profiles/unique1024-glibc-rust.cg.gz"
        with gzip.open(path, "rt") as f:
            cls.text = f.read()

    def test_exclusive_costs(self):
        c = costs(self.text, "rust", "glibc")
        self.assertEqual(sum(c.values()), 116579318)
        self.assertEqual(round(100 * (c["alloc"] + c["free"]) / sum(c.values()), 2), 83.72)

    def test_nested_calls(self):
        self.assertEqual(group(["record_window", "upb_Arena_Free", "free", "malloc"]), "free")
        self.assertEqual(group(["record_window", "upb_Message_DeepClone", "realloc", "free"]), "alloc")

    def test_wrong_peer_and_allocator(self):
        for args in [("upb", "glibc"), ("rust", "jemalloc")]:
            with self.assertRaises(ValueError):
                costs(self.text, *args)

    def test_incomplete_window(self):
        damaged = re.sub(r"(cfn=kernel_packed::record_window[^\n]*\ncalls=)\d+",
                         r"\g<1>0", self.text)
        with self.assertRaisesRegex(ValueError, "unbalanced"):
            costs(damaged, "rust", "glibc")

    def test_bad_total(self):
        with self.assertRaisesRegex(ValueError, "incomplete"):
            costs(self.text.replace("totals: 116579318", "totals: 1"), "rust", "glibc")


if __name__ == "__main__":
    unittest.main()
