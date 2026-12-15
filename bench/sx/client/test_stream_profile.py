import gzip
from pathlib import Path
import unittest
from unittest.mock import patch

import stream_profile as profile


SAVED = Path(__file__).resolve().parents[3] / "docs/evidence/sx-client-stream"


class StreamProfileTests(unittest.TestCase):
    def test_saved_windows_reconcile_against_verified_replies(self):
        times, profiles, scheduler = profile.results(SAVED)
        self.assertEqual((len(times), len(profiles), len(scheduler)), (12, 6, 12))
        rows = profile.samples(SAVED, "profile")
        for key, (counts, cost) in profiles.items():
            self.assertEqual(counts["replies"], rows[key]["calls"])
            self.assertGreater(cost["driver"], 0)
            self.assertGreater(cost["outside"], 0)
            self.assertGreater(counts["poll"], counts["replies"])
            self.assertEqual("upload" in cost, key[1] == "pbrs")
            self.assertEqual("boxed" in cost, key[1] == "tonic")

    def test_explicit_replay_without_linux_scheduler_stats(self):
        timed, profiles, scheduler = profile.results(SAVED, include_scheduler=False)
        self.assertEqual((len(timed), len(profiles)), (12, 6))
        self.assertIsNone(scheduler)

    def test_rejects_profile_spliced_into_timing_pair(self):
        timed = profile.samples(SAVED, "time")
        traced = profile.samples(SAVED, "profile")
        timed[1, "tonic"] = traced[1, "tonic"]
        with patch.object(profile, "samples", side_effect=[timed, traced]):
            with self.assertRaisesRegex(ValueError, "profile reused"):
                profile.results(SAVED, include_scheduler=False)

    def test_wrong_window_or_changed_costs_cannot_score(self):
        text = gzip.decompress((SAVED / "pbrs-1.cg.gz").read_bytes()).decode()
        row = profile.samples(SAVED, "profile")[1, "pbrs"]
        for key, value in (("client", "tonic"), ("rep", "2"), ("start", "0"), ("calls", row["calls"] - 1)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                profile.callgrind(text, {**row, key: value})
        for original, bad in (("part: 2", "part: 1"), ("totals:", "missing:"),
                              ("summary: ", "summary: 99"), ("8Snapshot4take", "changed"),
                              ("7runtime4task3raw4poll", "unrecognized"),
                              ("4Slot6record", "changed"), ("\n0 ", "\n0 9")):
            with self.subTest(marker=original), self.assertRaises(ValueError):
                profile.callgrind(text.replace(original, bad), row)


if __name__ == "__main__":
    unittest.main()
