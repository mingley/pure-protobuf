"""Validate the field lookup experiment and print per-case results without compiling Rust."""
import argparse
import csv
import hashlib
from pathlib import Path
from statistics import median
import sys

from capture import ARMS, BASE, HERE, MASKS, SCHEMAS, shared

SOURCE = "6adfc05243f5911064ed3a1c2c855cdfe53c4dfc"
SOURCE_HASHES = ("a4ad7bcd20e0ca3c4c3d2c45695913a123bbe0ce8128fa6ba97eecb8a9dfab62",
                 "2bdfccdf99b63e8e4bbfd69768797ccc8bfdaff38c3a84f139a56cc057446397")
EXTRA = {"upper", "short", "qualified-upper", "upper-short", "upper-prefix", "missing-empty",
         "missing-qualified", "missing-qualified-upper", "missing-upper", "missing-utf8"}


def load(folder):
    timing = shared["load"](folder / "timing.json.gz")
    records = []
    for side, pin, sha in zip(ARMS, (BASE, SOURCE), SOURCE_HASHES, strict=True):
        path = folder / side / "costs.json.gz"
        assert timing["digests"][side + "/costs.json.gz"] == hashlib.sha256(path.read_bytes()).hexdigest()
        record = shared["load"](path)
        assert record["source"] == pin
        assert record["inputs"]["probe/pbrs-0.2.4/src/dynamic.rs"] == sha
        records.append(record)
    first, last = records
    assert set(first["inputs"]) == set(last["inputs"])
    changed = {k for k, v in first["inputs"].items() if last["inputs"][k] != v}
    assert changed == {"probe/pbrs-0.2.4/src/dynamic.rs"}
    return first, last, timing


def compare(before, after):
    # Reuse the exact key sets from the field map study plus ten fallback cases.
    baseline = shared["load"](HERE.parent / "reflection-field-maps/measurements.json.gz")
    assert set(before["costs"]) == set(after["costs"]) == set(SCHEMAS)
    for s in SCHEMAS[:4]:
        assert before["inputs"][s+".fds"] == baseline["sha256"][s+".fds"]
    for s in SCHEMAS:
        reference = baseline["costs"][s]["maps"]
        expected = set(reference) | (EXTRA if s == "collision" else set())
        start, end = before["costs"][s], after["costs"][s]
        assert set(start) == set(end) == expected
        for case, (n, *old) in start.items():
            count, *new = end[case]
            assert n == count > 0 and (case not in reference or n == reference[case][0])
            assert all(x >= 0 for x in old+new) and min(old[0], new[0]) > 0
            yield (s, case, old, new)
    assert set(before["parses"]) == set(after["parses"]) == set(shared["CASES"])
    for key, old in before["parses"].items():
        yield ("parse", key, old, after["parses"][key])


def guard(pairs):
    problems = []
    for schema, case, old, new in pairs:
        for metric, a, b in zip(("instructions", "requests", "bytes"), old, new, strict=True):
            if b*100 > a*101:
                problems.append((schema, case, metric, a, b))
        if case == "missing-name":
            if old[1:] != [8192, 90112] or new[1:] != [0, 0] or new[0]*100 > old[0]*98:
                problems.append((schema, case, "target", old, new))
    return problems


def rows(before, after, timing):
    for masks, trial in zip(MASKS, timing["trials"], strict=True):
        assert tuple(trial["cpus"]) == masks
        blocks = trial["blocks"]
        assert len(blocks) == 8 and all(set(b["lookup"]) == set(SCHEMAS) for b in blocks)
        for side, data in zip(ARMS, (before, after), strict=True):
            for schema, cases in data["costs"].items():
                assert all(set(b["lookup"][schema][side]) == set(cases) for b in blocks)
                for key, (n, ir, calls, size) in cases.items():
                    samples = [b["lookup"][schema][side][key] for b in blocks]
                    assert all(k == n and c > 0 and 0 < low <= high for k, c, low, high in samples)
                    yield (schema, key, side, masks[0], 1, n, ir/4096, calls/4096, size/4096,
                           median(r[1] for r in samples)/65536, median(r[2] for r in samples),
                           median(r[3] for r in samples))
        for readers, mask in zip((1, 4), masks, strict=True):
            for side, costs in zip((*ARMS, "peer"), (before["parses"], after["parses"], timing["peer"]), strict=True):
                trials = [b["parses"][str(readers)][side] for b in blocks]
                assert all(set(t) == set(costs) == set(shared["CASES"]) for t in trials)
                for key, (ir, calls, size) in costs.items():
                    samples = [t[key] for t in trials]
                    ops = readers * (1024 if key.startswith("words.") else 16384)
                    assert all(n == ops and min(c, w, lo) > 0 and lo <= hi for n, c, w, lo, hi in samples)
                    yield ("parse", key, side, mask, readers, "", ir/256, calls, size,
                           median(t[1] for t in samples)/ops, median(t[3] for t in samples),
                           median(t[4] for t in samples))


def summary(timing, pairs, results):
    print(BASE, "->", SOURCE, timing["cpu"], timing["quota"], *timing["versions"])
    for trial in timing["trials"]:
        print(trial["cpus"], "throttled µs", trial["end"]["throttled_usec"] - trial["start"]["throttled_usec"])
    print("Dev-loop before / after. Instructions per operation, requests and requested bytes.")
    for schema, case, old, new in pairs:
        n = 256 if schema == "parse" else 4096
        divisor = 1 if schema == "parse" else n
        print(schema, case, round(old[0]/n, 2), round(new[0]/n, 2),
              "%+.2f%%" % (100*(new[0]/old[0]-1)), *[v/divisor for v in old[1:]+new[1:]])
    print("Median CPU ns, p50 and p99 ns. Use --csv for all cells.")
    for s, key, arm, cpu, readers, *values in results:
        if (s == "channelz" and key in ("missing-name", "proto", "json")) or (
                s == "parse" and key in ("one.8", "nested.8")):
            print(s, key, arm, cpu, readers, *(round(v, 2) for v in values[-3:]))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("enable Python assertions")
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--folder", type=Path, default=HERE)
    cli.add_argument("--csv", action="store_true")
    args = cli.parse_args()
    first, last, clock = load(args.folder)
    pairs = list(compare(first, last))
    results = list(rows(first, last, clock))
    if args.csv:
        out = csv.writer(sys.stdout, lineterminator="\n")
        out.writerow("schema case arm cpus readers keys single_ir single_requests single_bytes cpu_ns p50_ns p99_ns".split())
        out.writerows(results)
    else:
        summary(clock, pairs, results)
    regressions = guard(pairs)
    if regressions:
        raise SystemExit(f"Dev-loop guard failed on {regressions}")
    if not args.csv:
        print("Dev-loop instruction and allocation checks passed for", len(pairs), "pairs.")
