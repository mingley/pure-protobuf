"""Check the saved captures and the guards on comparisons."""
import gzip
import json
import unittest

from report import HERE, validate


def load(filename):
    return json.loads(gzip.decompress((HERE / filename).read_bytes()))


class ReportTest(unittest.TestCase):
    def test_profiles_and_allocations_repeated(self):
        first = load("samples.json.gz")
        repeat = load("repeat.json.gz")
        validate(first)
        validate(repeat)
        self.assertEqual(first["allocations"], repeat["allocations"])

    def test_reject_unpaired_or_mismatched_rows(self):
        for field, reason in [("rows", "unpaired samples"), ("tails", "tail cells")]:
            with self.subTest(field=field):
                data = load("samples.json.gz")
                rows = data["timing"]["sibling"][0][field]
                rows[0] = rows[1]
                with self.assertRaisesRegex(ValueError, reason):
                    validate(data)
        data = load("samples.json.gz")
        data["timing"]["inline"][0]["sha256"]["inline"] = "unexpected"
        with self.assertRaisesRegex(ValueError, "binary"):
            validate(data)


if __name__ == "__main__":
    unittest.main()
