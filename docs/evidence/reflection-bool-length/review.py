"""Audit the PK-18s boolean size profiles and timing blocks without building Rust."""
import argparse
import gzip
import json
from pathlib import Path
import sys

STUDY = Path(__file__).resolve().parent
sys.path.insert(0, str(STUDY.parent / "reflection-fixed-write"))
from check import KEYS, SIDES, blocks, check_writes, direction, export, paired, read, validate

TARGETS = ("bool/length",)
GUARDS = (
    "bool/fresh", "bool/reuse", "empty/length", "one/reuse", "words-9/length",
    "double-9/length", "words/fresh", "words/reuse", "double/fresh", "double/reuse",
)
SETS = {"": 156, "-reordered": 156, "-wide": 156, "-suffix": 30, "-flags": 60}


def costs(folder):
    tables = {}
    for suffix, n in SETS.items():
        tables[suffix] = group = {s: read(folder, s + suffix) for s in SIDES}
        base = group["current"]
        assert len(base) == n and all(d.keys() == base.keys() for d in group.values())
        for k, (size, ir, calls, total) in base.items():
            assert ir > 0 and total >= calls >= 0
            for side, data in group.items():
                width, instr, count, requested = data[k]
                assert width == size and instr > 0 and requested >= count >= 0
                if suffix == "-reordered":
                    original = tables[""][side][k]
                    assert [width, count, requested] == [original[0], *original[2:]]
            active = suffix in ("", "-reordered") and k in TARGETS
            _, i, c, t = group["checked"][k]
            assert c <= calls and t <= total and 100 * i <= (98 if active else 101) * ir, (suffix, k)
            if active:
                assert calls == c == total == t == 0
    return tables


def misses(samples, key, label, consumers):
    return any(paired(samples[f"{client}.{d}"][i:i+4], key, "peer", label, metric) < 3
               for client in consumers for d in (0, 1) for i in (0, 4, 8) for metric in range(2, 6))


def compare(tables, samples):
    for suffix, group in tables.items():
        delta = {k: 100 * (v[1] / group["current"][k][1] - 1)
                 for k, v in group["checked"].items()}
        peak = max(delta, key=delta.get)
        print(suffix or "original", len(delta), "worst instruction change", peak, f"{delta[peak]:+.3f}%")
    for k in TARGETS:
        print(k, "instructions per operation", *(f"{s} {tables[''][s][k][1]/256:.3f}" for s in SIDES))
    for client, rows in samples.items():
        losses = [k for k in rows[0]["base"] if direction(rows, k) == "slower"]
        print(client, "all CPU losses", losses)
        for k in TARGETS + GUARDS:
            if k not in rows[0]["base"]:
                continue
            print(client, k, direction(rows, k))
            for a, b in (("base", "trial"), ("repeat", "trial"), ("base", "repeat"), ("peer", "trial")):
                print(" ", a + "/" + b, "CPU elapsed p50 p99",
                      *(f"{paired(rows, k, a, b, i):.3f}" for i in range(2, 6)),
                      "CPU by block", *(f"{v:.3f}" for v in blocks(rows, k, a, b)))
    failures = [(c, k) for c, runs in samples.items() for k in TARGETS + GUARDS
                if k in runs[0]["base"] and (direction(runs, k) == "slower" or
                   (k in TARGETS and direction(runs, k) != "faster"))]
    print("Missing target wins or consistent CPU losses on controls", failures)
    for group in (("original",), ("reordered",), ("original", "reordered")):
        for op in ("fresh", "reuse", "length"):
            keys = [k for k in tables[""]["current"] if k.endswith("/" + op)]
            assert len(keys) == 52
            for label in ("base", "trial"):
                lost = [k.split("/")[0] for k in keys if misses(samples, k, label, group)]
                print("+".join(group), op, label, "3x in all blocks", 52-len(lost), "of 52. Misses", *lost)
        losses = [k for k in tables[""]["current"] if all(
            direction(samples[f"{c}.{d}"], k) == "slower" for c in group for d in (0, 1))]
        print("+".join(group), "CPU losses across both builds and both baselines", losses)


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=STUDY)
    parser.add_argument("--csv", action="store_true")
    args = parser.parse_args()
    data = costs(args.directory)
    check_writes(args.directory, data[""])
    samples = json.loads(gzip.decompress((args.directory / "samples.json.gz").read_bytes()))
    validate(samples, data[""]["current"])
    (export if args.csv else compare)(data, samples)
