"""Run from the repository root to check the combined README replay."""
from pathlib import Path
import subprocess
import sys
import unittest


HERE = Path(__file__).resolve().parent


def run(script, *args):
    return subprocess.check_output([sys.executable, "-B", script, *args], text=True)


class ReadmeReplay(unittest.TestCase):
    def test_same_samples_as_individual_reports(self):
        codec = run(HERE / "summary.py", "--codec-only")
        rpc = run(HERE.parent / "grpc-endpoints-20261214" / "report.py")
        combined = run(HERE / "summary.py")
        self.assertIn("Protobuf source 754d694", codec)
        source = rpc.split()[0]
        self.assertTrue(source.startswith("240cf1a"))
        self.assertEqual(combined, f"{codec}\ngRPC source {source}\n{rpc}")


if __name__ == "__main__":
    unittest.main()
