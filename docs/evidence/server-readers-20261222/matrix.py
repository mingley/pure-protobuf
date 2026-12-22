"""Measure server variants against an unchanged Tonic client. Run at the repository root."""
import argparse
from collections import Counter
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
from report import validate

ARMS = ("base", "readers", "accept", "tonic", "trailers", "repeat", "spacing", "tonic2")
TRIALS = ("readers", "accept", "trailers", "spacing")
BLOCKS = range(len(ARMS))
MASKS = ["0,1", "2,3"]


def schedule():
    for block in BLOCKS:
        cases = CASES.copy()
        random.Random(8215 + block).shuffle(cases)
        for case in cases:
            offset = block + CASES.index(case)
            order = [ARMS[(offset + i) % len(ARMS)] for i in (0, 1, 7, 2, 6, 3, 5, 4)]
            yield block, case, order, MASKS[::-1] if block % 2 else MASKS


def check(e, block, case, order, masks, hashes):
    assert e["block"] == block and tuple(e["case"]) == case and e["masks"] == masks
    assert e["hashes"] == hashes and list(hashes) == ["base", *TRIALS]
    assert len(set(hashes.values())) == len(hashes) and all(len(h) == 64 for h in hashes.values())
    assert [r["arm"] for r in e["rows"]] == order
    return {r["arm"]: validate(r, case, server_trial=True) for r in e["rows"]}


def measure(out, paths):
    bins = dict(zip(["base", *TRIALS], paths, strict=True))
    hashes = dict(zip(bins, identity(*paths), strict=True))
    assert set(range(4)) <= os.sched_getaffinity(0)
    out.mkdir(parents=True, exist_ok=True)
    lock = os.environ.get("PBRS_BENCH_LOCK", "/tmp/pbrs-bench.lock")
    for group in schedule():
        block, case, order, masks = group
        dest = out / f"{block}-{case[0]}.json.gz"
        if dest.exists():
            check(json.loads(gzip.decompress(dest.read_bytes())), *group, hashes)
            continue
        rows = []
        with open(lock, "a") as handle:
            fcntl.flock(handle, fcntl.LOCK_EX)
            for role in order:
                arm = "after" if role in TRIALS else ("tonic" if role == "tonic2" else role)
                row = run(bins["base"], bins.get(role), arm, case, masks, servers=True)
                row["arm"] = role
                rows.append(row)
        e = dict(block=block, case=case, masks=masks, hashes=hashes, rows=rows)
        part = dest.with_suffix(".tmp")
        part.write_bytes(gzip.compress(json.dumps(e, separators=(",", ":")).encode(), mtime=0))
        part.replace(dest)
        cells = check(e, *group, hashes)
        print(block, case[0], [(name, r["ok"], r["failed"], r["drops"]) for name, r in cells.items()],
              flush=True)
    assert list(hashes.values()) == identity(*paths)


def report(data, archive):
    if data.is_dir():
        entries = [json.loads(gzip.decompress(f.read_bytes())) for f in data.glob("*.json.gz")]
    else:
        with gzip.open(data) as f:
            entries = [json.loads(line) for line in f]
    ordered = sorted(entries, key=lambda e: (e["block"], e["case"][0]))
    groups = sorted(schedule(), key=lambda g: (g[0], g[1][0]))
    hashes = ordered[0]["hashes"]
    results = {c[0]: [] for c in CASES}
    errors = Counter()
    for entry, group in zip(ordered, groups, strict=True):
        results[group[1][0]].append(check(entry, *group, hashes))
        for row in entry["rows"]:
            for status, n in row["metrics"]["status_errors"].items():
                if status != "QUEUE_OVERFLOW":
                    errors[group[1][0], row["arm"], status] += n
    if archive:
        packed = b"".join(json.dumps(e, separators=(",", ":")).encode() + b"\n" for e in ordered)
        archive.write_bytes(gzip.compress(packed, mtime=0))

    print("# Fixed Tonic client and eight server arms\n")
    print("[Method and decisions](README.md) · [Window summaries](samples.jsonl.gz)\n")
    for key, digest in hashes.items():
        print(f"- {key} `{digest}`")
    print("\nDev-loop. Counts sum eight windows. Other values are medians of the eight run")
    print("summaries, except worst p99. QPS counts successes through drain, CPU is")
    print("process µs per success, RSS is peak server MiB. Latencies in µs include")
    print("failed calls and scheduling lag. Drops never started. First is first")
    print("response p99, including partial streams. Lag is generator p99.\n")
    print("| Case | Server | Offered | OK | Failed | Drops | QPS | p50 | p99 | Worst p99 | First | Lag | Server CPU | Client CPU | RSS |")
    print("|---|---|" + "---:|" * 13)
    for name, blocks in results.items():
        for role in ARMS:
            rows = [b[role] for b in blocks]
            v = {k: median(r[k] for r in rows) for k in rows[0]}
            totals = " | ".join(str(sum(r[k] for r in rows)) for k in ("offered", "ok", "failed", "drops"))
            first = f"{v['first']:.1f}" if v["first"] else "–"
            print(f"| {name} | {role} | {totals} | {v['qps']:.0f} | {v['p50']:.1f} | {v['p99']:.1f} | "
                  f"{max(r['p99'] for r in rows):.1f} | {first} | {v['lag']:.1f} | "
                  f"{v['server']:.2f} | {v['client']:.2f} | {v['rss']:.1f} |")

    print("\n## Scheduled windows\n")
    print("All offers must succeed and maximum lag must be at most 10% of end-to-end p50.")
    print("Check those counts before interpreting latency or throughput ratios.\n")
    print("| Case | Server | No failed RPCs | All offers succeeded | Passed | Worst lag (µs) |")
    print("|---|---|---:|---:|---:|---:|")
    for name, *_, rate, _ in CASES:
        if rate:
            for role in ARMS:
                rows = [b[role] for b in results[name]]
                print(f"| {name} | {role} | {sum(r['failed'] == 0 for r in rows)} | "
                      f"{sum(r['ok'] == r['offered'] for r in rows)} | "
                      f"{sum(r['valid'] for r in rows)} | {max(r['peak'] for r in rows):.1f} |")

    print("\n## Paired ratios\n")
    print("Median of eight within-block left/right ratios. Parentheses count strictly")
    print("higher QPS or lower CPU and p99. The repeat uses the base executable. Tonic2 repeats Tonic.\n")
    print("| Case | Left / right | QPS | Server CPU | p99 | First p99 |")
    print("|---|---|---:|---:|---:|---:|")
    for name, blocks in results.items():
        pairs = [(a, b) for a in TRIALS for b in ("base", "repeat", "tonic")]
        for a, b in [*pairs, ("spacing", "readers"), ("repeat", "base"), ("tonic2", "tonic")]:
            cells = []
            for k in ("qps", "server", "p99", "first"):
                if not blocks[0][b][k]:
                    cells.append("–")
                    continue
                rs = [r[a][k] / r[b][k] for r in blocks]
                wins = sum(x > 1 if k == "qps" else x < 1 for x in rs)
                cells.append(f"{median(rs):.3f} ({wins})")
            print(f"| {name} | {a} / {b} | " + " | ".join(cells) + " |")

    print("\n## Dispatch failures\n")
    for (name, role, status), count in sorted(errors.items()):
        print(f"- {name} {role} × {count} `{status}`")
    if not errors:
        print("No dispatched RPC failed.")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("--measure", type=Path, nargs=5, metavar=("BASE", "READERS", "ACCEPT", "TRAILERS", "SPACING"))
    parser.add_argument("--archive", type=Path)
    args = parser.parse_args()
    if args.measure:
        measure(args.data, args.measure)
    else:
        report(args.data, args.archive)
