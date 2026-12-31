"""Compare two builds and Tonic against one fixed Tonic server, or summarize an archive.

run.py BEFORE AFTER OUT.jsonl.gz   measure (about seven minutes, CPUs 0-3)
run.py samples.jsonl.gz            print the table from existing records
"""
import argparse
import gzip
import json
from pathlib import Path
from statistics import median
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "scheduling-20261219/admission-queue/indexed"))
import load  # noqa: E402

NAMES = {"before": "before", "indexed": "after", "tonic": "tonic"}


def measure(before, after, out):
    with tempfile.TemporaryDirectory() as folder:
        blocks = Path(folder) / "blocks"
        load.measure(argparse.Namespace(before=before, indexed=after, directory=blocks,
                                        server_cpus="0,1", client_cpus="2,3"))
        with gzip.open(out, "xt") as archive:
            for path in sorted(blocks.glob("*.gz")):
                with gzip.open(path, "rt") as record:
                    archive.write(json.dumps(json.load(record), separators=(",", ":")) + "\n")


def cells(row):
    m = row["metrics"]
    first, end = m["first_response_latency_nanos"], m["e2e_latency_nanos"]
    return (m["successful_rpcs"] * 1e9 / m["duration_nanos"],
            row["client_cpu"] * 1e6 / m["successful_rpcs"],
            first["p50_nanos"] / 1e6, first["p99_nanos"] / 1e6,
            end["p50_nanos"] / 1e6, end["p99_nanos"] / 1e6)


def report(path):
    runs, dropped = {}, {}
    with gzip.open(path, "rt") as archive:
        for line in archive:
            record = json.loads(line)
            for row in record["rows"]:
                key = record["case"][0], row["label"]
                runs.setdefault(key, {})[record["block"]] = cells(row)
                m = row["metrics"]
                assert not m["failed_rpcs"] and not m["timeouts"], key
                dropped[key] = dropped.get(key, 0) + m["queue_overflows"]
    print("| Load | Client | RPC/s | vs before | vs Tonic | CPU µs | First p50 | First p99 | End p50 | End p99 | Dropped offers |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, *_ in load.CASES:
        if (name, "before") not in runs:
            continue
        for label in load.PEERS:
            mine = runs[name, label]
            ratios = [median(mine[b][0] / runs[name, peer][b][0] for b in mine)
                      for peer in ("before", "tonic")]
            rate, *rest = (median(v[i] for v in mine.values()) for i in range(6))
            print(f"| {name} | {NAMES[label]} | {rate:,.0f} | {ratios[0]:.3f}× | {ratios[1]:.3f}× | "
                  + " | ".join(f"{v:.2f}" for v in rest) + f" | {dropped[name, label]:,} |")


if __name__ == "__main__":
    if len(sys.argv) == 4:
        measure(*map(Path, sys.argv[1:]))
    report(sys.argv[-1])
