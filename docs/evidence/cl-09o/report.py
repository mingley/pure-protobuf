"""Replay the admission probe from one compressed capture or raw run files."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import re
from statistics import median

from probe import MODES, N, WARM, SEED, STEP, check, parse, schedule, sha, topology

HERE = Path(__file__).resolve().parent
PREVIOUS = "b0c83fee11ca18418365e1a578c1e723dde2a4d8b082c2af4b35c7d2a39bcce9"


def read(root):
    if root.is_file():
        return json.loads(gzip.decompress(root.read_bytes()))
    meta = json.loads((root / "manifest.json").read_text())
    rows = [json.loads(line) for line in (root / "windows.jsonl").read_text().splitlines()]
    for r, (block, role) in zip(rows, schedule(), strict=True):
        r["data"] = (root / f"{block}-{role}.txt").read_text()
    return [meta, rows]


def prior(file):
    check(sha(file) == PREVIOUS, "CL-09m rows changed")
    old = [json.loads(s) for s in file.read_text().splitlines()]
    paced = [r for r in old if r["offer_us"] * 1000 == STEP]
    check(len(paced) == 72 and all(r["lag99_ns"] * 10 > r["p50_ns"] for r in paced),
          "CL-09m lag")
    return [r["p50_ns"] for r in paced]


def validate(meta, rows):
    check(meta["source"] == sha(HERE / "admit.rs"), "source changed")
    check(re.fullmatch("[0-9a-f]{64}", meta["binary"]), "binary hash")
    check(meta["sender"] != meta["receiver"], "affinity")
    check((meta["step_ns"], meta["warm"], meta["measured"], meta["seed"])
          == (STEP, WARM, N, SEED), "workload")
    check(meta["guard_ns"] == 80_000 and meta["modes"] == MODES, "mode parameters")
    topology(meta)
    check(len({r["sha256"] for r in rows}) == len(rows), "duplicate window")
    values = []
    for r, key in zip(rows, schedule(), strict=True):
        check((r["block"], r["role"]) == key, "order")
        check(type(r["throttled"]) is int and r["throttled"] >= 0, "throttle count")
        data = r["data"].encode()
        check(hashlib.sha256(data).hexdigest() == r["sha256"], "samples changed")
        values.append(parse(data, meta["guard_ns"] if key[1] == "guard" else 0))
    return values


def classify(guard, early, submit, admission, budget):
    # Budget is an RPC p50 in ns. Compare against one tenth before rounding.
    read_late = sum(10 * (v - guard) > budget for v in early)
    send_late = sum(10 * v > budget for v in submit)
    recv_late = sum(10 * v > budget for v in admission)
    handoff_late = sum(10 * (a - s) > budget
                       for a, s in zip(admission, submit, strict=True))
    return read_late, send_late - read_late, recv_late - send_late, recv_late, handoff_late


def summarize(saved, budgets):
    meta, rows = saved
    parsed = validate(meta, rows)
    print(f"{len(rows)*N:,} offers plus {len(rows)*WARM} warmups,"
          f" {sum(r['throttled'] for r in rows)} cgroup throttle events")
    print(f"CL-09m budgets in µs (min/median/max) "
          f"{min(budgets)/10000:.4f} / {median(budgets)/10000:.4f} / {max(budgets)/10000:.4f}")
    observed = [v for *_, admit, _ in parsed for v in admit]
    print(f"Earliest admission {min(observed)/1000:.3f} µs after due,"
          f" {sum(x >= STEP for x in observed):,} at least one tick late")
    print("All durations in µs. CPU per tick includes warmups.")
    print("| Block | Arm | Timer p99 | Submit p50 | Submit p99 | Handoff p99 | Admission p50 | Admission p99 | > widest budget | ≥ 250 µs | Process CPU | Sender CPU | Receiver CPU |")
    print("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    windows = {}
    for r, (cpu, send, recv, wake, admit, early) in zip(rows, parsed):
        handoff = [y-x for x, y in zip(wake, admit)]
        w, a, h = sorted(wake), sorted(admit), sorted(handoff)
        windows[r["block"], r["role"]] = cpu, w[9899], a[9899]
        vals = [sorted(early)[9899], w[4999], w[9899], h[9899], a[4999], a[9899]]
        fields = [str(r["block"]+1), r["role"]]
        fields.extend(f"{v/1000:.2f}" for v in vals)
        fields.extend([str(sum(v*10 > max(budgets) for v in a)), str(sum(v >= STEP for v in a))])
        fields.extend(f"{v/(WARM+N)/1000:.2f}" for v in (cpu, send, recv))
        print("| " + " | ".join(fields) + " |")
    print("Offers exceeding the widest historical budget, by first crossing.")
    print("Block, timer, after timer through submit, after submit, total, handoff alone")
    totals = []
    for row, (_, _, _, send, recv, early) in zip(rows, parsed, strict=True):
        if row["role"] == "guard":
            counts = classify(meta["guard_ns"], early, send, recv, max(budgets))
            totals.append(counts)
            print(row["block"] + 1, *counts)
    print("All guarded", *map(sum, zip(*totals, strict=True)))
    for j, label in enumerate(("process CPU", "submit p99", "admission p99")):
        for arm in ("repeat", "guard"):
            ratios = [windows[i, arm][j]/windows[i, "base"][j] for i in range(3)]
            print(f"{label} {arm}/base {min(ratios):.3f}–{max(ratios):.3f}, median {median(ratios):.3f}")
    for arm in MODES:
        print(arm, "admission p99 within historical budgets (out of 72 per block)",
              [sum(windows[i, arm][2]*10 <= b for b in budgets) for i in range(3)])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", nargs="?", type=Path, default=HERE / "raw.json.gz")
    parser.add_argument("--prior", type=Path, default=HERE.parent / "cl-09m/rows.jsonl")
    parser.add_argument("--save", type=Path)
    args = parser.parse_args()
    saved = read(args.capture)
    summarize(saved, prior(args.prior))
    if args.save:
        with args.save.open("xb") as f:
            f.write(gzip.compress(json.dumps(saved).encode(), mtime=0))
