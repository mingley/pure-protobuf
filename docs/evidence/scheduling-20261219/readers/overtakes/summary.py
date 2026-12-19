"""Check the diagnostic output and regenerate the table from the archived summaries."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
from statistics import median

import admission_trace
from run import CASES


def collect(directory):
    items = []
    for path in sorted(directory.glob("*.json")):
        row = json.loads(path.read_text())
        with gzip.open(path.with_suffix(".csv.gz"), "rb") as raw:
            assert hashlib.file_digest(raw, "sha256").hexdigest() == row["trace_sha256"]
        with gzip.open(path.with_suffix(".csv.gz"), "rt") as raw:
            events, calls = admission_trace.read(raw)
        summary = admission_trace.summarize(events, calls, row["client"]["metrics"])
        assert summary == row["summary"]
        items.append(row)
    return items


def check(rows):
    expected = {(block, case) for block in range(6) for case in CASES}
    assert len(rows) == len(expected)
    assert len({x["trace_sha256"] for x in rows}) == len(rows)
    for row in rows:
        expected.remove((row["block"], tuple(row["case"])))
        assert row["binaries"] == rows[0]["binaries"]
        data = row["summary"]
        assert data["connections"] == 1
        assert data["attempts"] == data["committed"] + data["without_commit"]
        assert data["blocked_overtaken"] <= data["blocked_committed"] <= data["committed"]
        assert data["blocked_without_commit"] <= data["without_commit"]
        assert data["recorded_first"] == row["client"]["metrics"]["first_response_samples"]
        tail = data["single_attempt_at_or_above_first_p99"]
        assert tail["count"] > 0
        assert sum(tail[k + "_ns"]["sum"] for k in (
            "scheduled_to_actual", "actual_to_h2_start", "start_to_check",
            "check_to_commit", "commit_to_first")) == tail["first_ns"]["sum"]
    assert not expected


def render(rows):
    print("# Stream admission by arrival order\n")
    print("Six two-second blocks per case. Counts are totals. Percentiles and tail shares "
          "are medians of the six within-run values. See the [method](README.md).\n")
    print("| Load | Attempts | No ID | Blocked with ID | Overtaken | Younger IDs p50 | p99 | "
          "Repolls p99 | Tail check to ID | Tail younger IDs p50 | Failed RPCs |")
    print("| --- |" + " ---: |" * 10)
    for name, *_ in CASES:
        group = [row["summary"] for row in rows if row["case"][0] == name]
        tails = [row["single_attempt_at_or_above_first_p99"] for row in group]

        def total(k):
            return sum(row[k] for row in group)

        def mid(key, p):
            values = [row["blocked_counts"][key] for row in group]
            if any(x is None for x in values):
                return "—"
            return f"{median(v[p] for v in values):,.1f}"

        lost = sum(row["load"]["failed_rpcs"] for row in group)
        share = median(t["check_to_commit_ns"]["sum"] / t["first_ns"]["sum"] for t in tails)
        overtakes = median(t["later_check"]["p50"] for t in tails)
        print(f"| {name} | {total('attempts'):,} | {total('without_commit'):,} | "
              f"{total('blocked_committed'):,} | {total('blocked_overtaken'):,} | "
              f"{mid('later_check', 'p50')} | {mid('later_check', 'p99')} | "
              f"{mid('repolls', 'p99')} | {share:.2%} | {overtakes:,.1f} | {lost:,} |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--save", type=Path)
    args = parser.parse_args()
    if args.path.is_dir():
        rows = collect(args.path)
    else:
        with gzip.open(args.path, "rt") as stream:
            rows = [json.loads(line) for line in stream]
    check(rows)
    if args.save:
        with gzip.open(args.save, "xt") as stream:
            for row in rows:
                print(json.dumps(row, separators=(",", ":")), file=stream)
    render(rows)


if __name__ == "__main__":
    main()
