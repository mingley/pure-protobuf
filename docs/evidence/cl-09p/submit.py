"""Locate missed submission budgets in the saved CL-09p generator windows."""
import gzip
import json

from compare import GUARD, HERE, N, STEP, WARM, check, prior, validate


def split(data, p50):
    samples = [tuple(map(int, line.split())) for line in data.splitlines()[1:]]
    reads = []
    backlog = late_read = partial = 0
    slots = [[0] * 4 for _ in range(2)]
    for i, (timer, submit, _) in enumerate(samples[WARM:]):
        # The previous submit is one tick earlier. A single timer read may
        # cover several expirations, each with a different due time.
        last_timer, last_submit, _ = samples[WARM + i - 1]
        previous = last_submit - STEP
        read = timer - GUARD
        check(last_timer == timer + STEP or previous <= read, "read before previous submit")
        reads.append(read)
        if submit * 10 <= p50:
            continue
        if previous * 10 > p50:
            backlog += 1
        elif read * 10 > p50:
            late_read += 1
        elif max(previous, read) > 0:
            partial += 1
        else:
            slots[i // (N // 2)][i % 4] += 1
    return sorted(reads)[N * 99 // 100 - 1], (backlog, late_read, partial, sum(map(sum, slots))), slots


def replay():
    meta, rows = json.loads(gzip.decompress((HERE / "raw.json.gz").read_bytes()))
    validate(meta, rows)
    p50 = max(prior(HERE.parent / "cl-09m/rows.jsonl"))
    return {(r["block"] + 1, r["role"]): split(r["data"], p50) for r in rows}


if __name__ == "__main__":
    windows = replay()
    print("Block, arm, read p99 relative to due (µs), late submits, previous already late,",
          "read late, partial budget left, both by due, positions 0–3 by half for both by due")
    for (block, role), (read99, counts, slots) in windows.items():
        print(block, role, f"{read99 / 1000:.3f}", sum(counts), *counts, *slots)
    totals = list(map(sum, zip(*(counts for _, counts, _ in windows.values()), strict=True)))
    print("Total late submits", sum(totals), *totals)
