"""Negative controls for replays, using saved data only."""
import gzip
import json
from pathlib import Path
import unittest

from report import check_rates, check_rows

HERE = Path(__file__).resolve().parent


class ReplayTests(unittest.TestCase):
    def test_closed_loop_controls(self):
        def timing():
            return json.loads((HERE / "tls/timing.json").read_text())

        check_rows(timing(), True, False)
        for key, value, reason in (
            ("tls", False, "TLS mode"),
            ("client_tls", [], "handshake"),
            ("samples", 10, "population"),
            ("qps", 100, "throughput"),
            ("shape", "server_stream", "endpoint schedule"),
        ):
            with self.subTest(key=key):
                data = timing()
                data["cells"][0][key] = value
                with self.assertRaisesRegex(ValueError, reason):
                    check_rows(data, True, False)
        rows = timing()
        rows["cells"][0]["outcomes"]["unfinished_rpcs"] = 1
        with self.assertRaisesRegex(ValueError, "incomplete"):
            check_rows(rows, True, False)

    def test_rate_controls(self):
        data = json.loads(gzip.decompress((HERE / "rate-server.json.gz").read_bytes()))
        sha = data["server_sha256"]
        check_rates(data, "server", sha)
        with self.assertRaisesRegex(ValueError, "endpoint"):
            check_rates(data, "client", sha)
        with self.assertRaisesRegex(ValueError, "timing build"):
            check_rates(data, "server", "different")
        data["cells"][0]["metrics"]["first_unoffered_ns"] = 0
        with self.assertRaisesRegex(ValueError, "incomplete schedule"):
            check_rates(data, "server", sha)


if __name__ == "__main__":
    unittest.main()
