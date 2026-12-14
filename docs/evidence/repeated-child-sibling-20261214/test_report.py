"""Check the saved captures and the guards on comparisons."""
import gzip
from contextlib import redirect_stdout
from io import StringIO
import json
import unittest

from compare import CASES, saved
from report import HERE, validate


def load(filename):
    return json.loads(gzip.decompress((HERE / filename).read_bytes()))


class ReportTest(unittest.TestCase):
    def test_profiles_and_allocations_repeated(self):
        for first, repeat in [("samples.json.gz", "repeat.json.gz"),
                              ("terminal.json.gz", "terminal-repeat.json.gz")]:
            with self.subTest(capture=first):
                a, b = load(first), load(repeat)
                validate(a)
                validate(b)
                self.assertEqual(a["allocations"], b["allocations"])

    def test_short_report_matches_both_peers(self):
        output = StringIO()
        with redirect_stdout(output):
            saved()
        rows = output.getvalue().splitlines()[2:-2]
        self.assertEqual(len(rows), len(CASES))
        data = load("terminal.json.gz")
        validate(data)
        for (title, mode, n, op), row in zip(CASES, rows, strict=True):
            expected = [title]
            for peer in ("current", "prost"):
                raw = data["allocations"][peer]["rows"][f"{mode}{n} {op}"]
                expected.append(f"{raw['calls']} / {raw['bytes']:,}")
            self.assertEqual(" ".join(expected), " ".join(row.split()))

    def test_terminal_rejects_the_wrong_set_of_builds(self):
        data = load("terminal.json.gz")
        del data["study"]
        with self.assertRaisesRegex(ValueError, "missing builds"):
            validate(data)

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
