"""Split missed CL-09p admissions by the state observed at their due time."""
from collections import Counter
import gzip
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "phase"))
import phase
from compare import N, STEP, WARM, check, prior, validate

FIELDS = ("rejected", "on_time", "late_submit", "outstanding", "handoff", "combined")


def classify(samples, p50, warm):
    counts, ticks = Counter(), Counter()
    previous = None
    for i, (submit, admit) in enumerate(samples):
        due = i * STEP
        if admit != -1:
            check(admit >= submit >= 0, "invalid handoff")
            check(previous is None or due + admit >= previous, "reversed admissions")
        if i >= warm:
            if admit == -1:
                kind = "rejected"
            elif admit * 10 <= p50:
                kind = "on_time"
            elif submit * 10 > p50:
                kind = "late_submit"
            elif previous is not None and previous >= due:
                kind = "outstanding"
            elif (admit - submit) * 10 > p50:
                kind = "handoff"
                if previous is not None and due - previous >= 200_000:
                    counts["gap_200us"] += 1
            else:
                kind = "combined"
            counts[kind] += 1
            if admit >= STEP:
                ticks[kind] += 1
        # A rejected attempt has no admission. Carry forward the last
        # accepted timestamp, even across rejected offers and warmup.
        if admit != -1:
            previous = due + admit
    return counts, ticks


def replay():
    meta, earlier = json.loads(gzip.decompress((ROOT / "raw.json.gz").read_bytes()))
    validate(meta, earlier)
    raw = gzip.decompress((ROOT / "phase/raw.jsonl.gz").read_bytes())
    _, _, _, p50 = phase.replay(raw)
    check(p50 == max(prior(ROOT.parent / "cl-09m/rows.jsonl")), "different budget")
    shifted = [json.loads(line) for line in raw.splitlines()[1:]]
    for label, rows, skip in (("block", earlier, 1), ("phase", shifted, 2)):
        for r in rows:
            samples = [tuple(map(int, s.split()[1:])) for s in r["data"].splitlines()[skip:]]
            counts, ticks = classify(samples, p50, WARM)
            check(sum(counts[k] for k in FIELDS) == N, "unaccounted offers")
            key = r[label] + 1 if label == "block" else r[label] // 1000
            yield label, key, r["role"], counts, ticks


if __name__ == "__main__":
    totals = {}
    print("Capture, block or first due (µs), arm,", *FIELDS, "gap_200us, ≥tick by", *FIELDS[2:])
    for label, key, role, counts, ticks in replay():
        c, t = totals.setdefault(label, (Counter(), Counter()))
        c.update(counts)
        t.update(ticks)
        print(label, key, role, *(counts[k] for k in FIELDS), counts["gap_200us"],
              *(ticks[k] for k in FIELDS[2:]))
    for label, (c, t) in totals.items():
        print(label, "all arms", *(c[k] for k in FIELDS), c["gap_200us"],
              *(t[k] for k in FIELDS[2:]))
