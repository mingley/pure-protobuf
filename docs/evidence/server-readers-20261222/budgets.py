"""Hold each client fixed while varying the server DATA budget. Run at the repo root."""
import argparse
import fcntl
import gzip
import json
import os
from pathlib import Path
import random
from statistics import median
import sys

sys.path.insert(0, str(Path("docs/evidence/registration-20261220").resolve()))
from load import CASES, identity, run
from report import read, validate

ARMS = ("base", "matched", "tonic", "limit", "repeat", "tonic2")
UNITS = {"matched": 8_388_608, "limit": 65_536}
TESTS = [(client, case) for client in ("tonic", "native") for case in CASES
         if case[0] in ("delayed", "overload")
         or (client == "tonic" and case[0] in ("stream", "constant"))]


def schedule():
    for block in range(6):
        tests = TESTS.copy()
        random.Random(5821 + block).shuffle(tests)
        for client, case in tests:
            offset = block + TESTS.index((client, case))
            order = [ARMS[(offset + i) % 6] for i in (0, 1, 5, 2, 4, 3)]
            masks = ["2,3", "0,1"] if block % 2 else ["0,1", "2,3"]
            yield block, client, case, order, masks


def check(e, digest, block, client, case, order, masks):
    assert len(digest) == 64 and e["sha256"] == digest and e["block"] == block
    assert e["client"] == client and tuple(e["case"]) == case and e["masks"] == masks
    assert [row["arm"] for row in e["rows"]] == order
    assert all(row["option"] == UNITS.get(row["arm"]) for row in e["rows"])
    return {r["arm"]: validate(r, case, server_trial=True) for r in e["rows"]}


def measure(binary, out):
    digest, = identity(binary)
    assert set(range(4)) <= os.sched_getaffinity(0)
    out.mkdir(parents=True, exist_ok=True)
    lock = os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    for group in schedule():
        block, client, case, order, masks = group
        dest = out / f"{block}-{client}-{case[0]}.json.gz"
        if dest.exists():
            check(json.loads(gzip.decompress(dest.read_bytes())), digest, *group)
            continue
        rows = []
        with open(lock, "a") as handle:
            fcntl.flock(handle, fcntl.LOCK_EX)
            for role in order:
                arm = "tonic" if role in ("tonic", "tonic2") else "after"
                units = UNITS.get(role)
                row = run(binary, binary, arm, case, masks, servers=True,
                          fixed_client=client, frame_budget=units)
                row.update(arm=role, option=units)
                rows.append(row)
        e = dict(block=block, case=case, client=client, masks=masks, sha256=digest, rows=rows)
        part = dest.with_suffix(".tmp")
        part.write_bytes(gzip.compress(json.dumps(e, separators=(",", ":")).encode(), mtime=0))
        part.replace(dest)
        cells = check(e, digest, *group)
        print(block, client, case[0], [(name, r["ok"], r["failed"], r["drops"])
                                      for name, r in cells.items()], flush=True)
    assert identity(binary) == [digest]


def report(data, archive):
    entries = sorted(read(data), key=lambda e: (e["block"], e["client"], e["case"][0]))
    groups = sorted(schedule(), key=lambda g: (g[0], g[1], g[2][0]))
    digest = entries[0]["sha256"]
    results = {test: [] for test in TESTS}
    for e, group in zip(entries, groups, strict=True):
        cells = check(e, digest, *group)
        for row in e["rows"]:
            cell = cells[row["arm"]]
            errors = row["metrics"]["status_errors"]
            cell["named"] = sum(n for k, n in errors.items() if "too_many_data_frames" in k)
            assert cell["named"] <= cell["failed"]
        results[group[1:3]].append(cells)
    if archive:
        lines = "".join(json.dumps(e, separators=(",", ":")) + "\n" for e in entries)
        archive.write_bytes(gzip.compress(lines.encode(), mtime=0))

    print("# DATA budget comparison\n")
    print(f"One release binary for both peers. SHA-256 `{digest}`.\n")
    print("Each row covers six windows. Counts are totals. QPS counts successes including drain time.")
    print("CPU is server µs per success, including warmup, failed work and drain.")
    print("RSS is server high-water MiB. Latencies are µs.")
    print("Time, rate and memory columns are medians except worst scheduling lag.")
    print("p50 and p99 include failed completions and exclude pre-dispatch drops.")
    print("First is first valid reply p99, including calls that fail later.")
    print("Pass counts windows with full delivery and")
    print("maximum scheduling lag at most a tenth of median end-to-end latency.\n")
    print("Named is the subset of failures that explicitly say `too_many_data_frames`. "
          "Other errors can include a closed connection. Raw summaries retain the error strings.\n")
    for (client, case), runs in results.items():
        print(f"## {case[0]} with {client} client\n")
        print("| Server | Offered | OK | Failed | Named | Dropped | QPS | CPU | RSS | p50 | p99 | First | Lag p99 | Worst lag | Pass |")
        print("|---|" + "---:|" * 14)
        for role in ARMS:
            cells = [r[role] for r in runs]
            counts = [str(sum(c[k] for c in cells)) for k in ("offered", "ok", "failed", "named", "drops")]
            stats = [f"{median(c[k] for c in cells):.1f}" if k != "first" or case[1] == "server_stream" else "–"
                     for k in ("qps", "server", "rss", "p50", "p99", "first", "lag")]
            peak, passed = max(c["peak"] for c in cells), sum(c["valid"] for c in cells)
            print("| " + " | ".join([role, *counts, *stats, f"{peak:.1f}", str(passed)]) + " |")
        print("\nMedian paired QPS ratio and count of faster windows out of six. "
              "Ratios include incomplete delivery.\n")
        print("| Server | / base | / repeat | / tonic | / tonic2 |")
        print("|---|---:|---:|---:|---:|")
        for role in ("base", "repeat", "limit", "matched", "tonic2"):
            values = []
            for ref in ("base", "repeat", "tonic", "tonic2"):
                ratios = [r[role]["qps"] / r[ref]["qps"] for r in runs]
                values.append("–" if role == ref else f"{median(ratios):.3f} ({sum(x > 1 for x in ratios)})")
            print("| " + " | ".join([role, *values]) + " |")
        if (client, case) != TESTS[-1]:
            print()


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--archive", type=Path)
    args = parser.parse_args()
    if args.binary:
        measure(args.binary, args.data)
    else:
        report(args.data, args.archive)
