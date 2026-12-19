"""Recompute each queue table and check the recorded samples and call counts."""
import csv
import gzip
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parent
PYTHON = [sys.executable, "-B"]


def equal_table(script, path):
    output = subprocess.check_output([*PYTHON, ROOT / script, "report", path])
    assert output == (path / "cases.md").read_bytes(), path


def main():
    for study in (ROOT, ROOT / "batch", ROOT / "guarded"):
        for profile in ("release", "lto"):
            equal_table("run.py", study / profile)
    for name in ("one", "two", "three"):
        equal_table("run.py", ROOT / "pilots" / name)
    print("Nine queue tables matched.")
    with (ROOT / "allocations.csv").open() as stream:
        rows = list(csv.DictReader(stream))
    expected = {(label, n, phase) for label in ("before", "reuse")
                for n in (1, 2, 8, 31, 64, 257, 1024)
                for phase in ("cold", "repoll", "cancel", "refill", "drain", "warm", "second_drain")}
    for row in rows:
        label, n, phase = row["arm"], int(row["waiters"]), row["phase"]
        expected.remove((label, n, phase))
        assert int(row["token_bytes"]) == (8 if label == "before" else 24)
        if phase in ("repoll", "cancel") or (phase in ("refill", "warm") and label == "reuse"):
            assert int(row["calls"]) == int(row["requested_bytes"]) == 0
    assert not expected
    print("All allocation controls matched.")
    for study in (ROOT, ROOT / "batch"):
        path = study / "peer"
        with TemporaryDirectory() as tmp:
            reports = path / "reports.jsonl.gz"
            output = subprocess.check_output([*PYTHON, ROOT / "compare.py", reports, tmp])
            assert output == (path / "cases.md").read_bytes()
            assert (Path(tmp) / "calls.csv").read_bytes() == (path / "calls.csv").read_bytes()
            with gzip.open(reports) as stream:
                identity = json.loads(next(stream))["identity"]
            with (path / "binaries.sha256").open() as hashes:
                for line in hashes:
                    sha, label = line.split()
                    assert sha == identity[label]
        rev = "9e188dc0" if study == ROOT else "54f2b2fa"
        miri = (study / "miri.txt").read_text().splitlines()
        assert miri[0].startswith(rev) and sum(s.endswith(" ... ok") for s in miri) == 85
        with (study / "tests.csv").open() as stream:
            rows = list(csv.DictReader(stream))
        assert len(rows) == 27 and sum(int(r["passed"]) for r in rows) == 1534
        assert sum(int(r["ignored"]) for r in rows) == 2 and all(r["failed"] == "0" for r in rows)
        with (study / "interop.csv").open() as current, (ROOT.parent / "interop.csv").open() as previous:
            peers = list(csv.reader(current))
            assert all(r[0] == miri[0] for r in peers[1:])
            assert sorted(r[1:] for r in peers) == sorted(r[1:] for r in csv.reader(previous))
        for name in ("current-h2-soak", "grpc-resource-campaign"):
            with TemporaryDirectory() as tmp:
                raw = Path(tmp) / "report.json"
                raw.write_bytes(gzip.decompress((study / (name + ".json.gz")).read_bytes()))
                subprocess.run([*PYTHON, f"scripts/{name}.py", "--validate", raw], check=True)
    print("Both client tables, tests and interoperability outcomes matched.")
    path = ROOT / "trace"
    with gzip.open(path / "reports.jsonl.gz") as stream:
        builds = json.loads(next(stream))["builds"]
    with (ROOT / "peer" / "binaries.sha256").open() as hashes:
        assert builds == [line.split()[0] for line in hashes]
    output = subprocess.check_output([*PYTHON, ROOT / "saturation.py", path / "reports.jsonl.gz"])
    assert output == (path / "cases.md").read_bytes()
    print("First rejection table matched.")
    with (ROOT / "pressure" / "results.csv").open() as stream:
        results = list(csv.DictReader(stream))
    for name in ("red", "wake", "defer"):
        text = (ROOT / "pressure" / (name + ".txt")).read_text()
        status = "ok" if name == "defer" else "FAILED"
        error = "" if name == "defer" else "too_many_data_frames"
        assert f"two_reply_burst_all_readers_already_waiting ... {status}" in text
        assert ("too_many_data_frames" in text) == bool(error)
        assert ("36 passed; 0 failed" if name == "defer" else "35 passed; 1 failed") in text
        group = [r for r in results if r["policy"] == name]
        assert [int(r["iteration"]) for r in group] == list(range(25))
        for row in group:
            assert row["active_readers"] == status and row["error"] == error
            assert row["unread_limit"] == row["read_one_limit"] == "ok"
    assert len(results) == 75
    print("All recorded burst cases and controls matched.")


if __name__ == "__main__":
    main()
