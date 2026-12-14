"""Audit the PK-18t boolean write profiles and timing blocks without building Rust."""
import argparse
import gzip
import json
from pathlib import Path
import sys

STUDY = Path(__file__).resolve().parent
sys.path.insert(0, str(STUDY.parent / "reflection-fixed-write"))
from check import KEYS, SIDES, blocks, direction, export, paired, read, validate

TARGETS = ("bool/fresh", "bool/reuse")
GUARDS = (
    "bool/length", "empty/length", "one/reuse", "words-9/length",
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
            if active and k == "bool/fresh":
                assert calls == c == 1 and size == total == t == 259
            elif active:
                assert calls == c == total == t == 0
    return tables


def check_writes(folder, data):
    # The length prefix uses one two-byte slice. Only the trial sends
    # the 256 booleans in 32 additional slices. Scalar bytes are uncounted.
    before = (folder / "current.csv").read_text().splitlines()
    assert len(before) == 105
    for op in ("fresh", "reuse"):
        pos = before.index(f"bool,{op},259,1,2")
        before[pos] = f"bool,{op},259,33,258"
    assert (folder / "checked.csv").read_text().splitlines() == before
    for side in SIDES:
        keys = set()
        for line in (folder / (side + ".trace")).read_text().splitlines():
            key, size, trace = line.split(maxsplit=2)
            requests = json.loads(trace)
            assert key.endswith("/fresh") and key not in keys
            keys.add(key)
            n, _, count, total = data[side][key]
            assert (int(size), len(requests), sum(requests)) == (n, count, total)
        assert len(keys) == 52


def peer_ratios(samples, key, label, consumers):
    for client in consumers:
        for d in (0, 1):
            rows = samples[f"{client}.{d}"]
            for i in (0, 4, 8):
                for metric in range(2, 6):
                    yield paired(rows[i:i+4], key, "peer", label, metric)


def misses(samples, key, label, consumers):
    return any(v < 3 for v in peer_ratios(samples, key, label, consumers))


def compare(tables, samples):
    for suffix, group in tables.items():
        delta = {k: 100 * (v[1] / group["current"][k][1] - 1)
                 for k, v in group["checked"].items()}
        peak = max(delta, key=delta.get)
        print(suffix or "original", len(delta), "worst instruction change", peak, f"{delta[peak]:+.3f}%")
    for k in TARGETS:
        print(k, "instructions per operation", *(f"{s} {tables[''][s][k][1]/256:.3f}" for s in SIDES))
        for label in ("base", "repeat", "trial"):
            ratios = list(peer_ratios(samples, k, label, ("original", "reordered")))
            print(k, label, "minimum peer ratio", f"{min(ratios):.4f}",
                  "at least 3x", sum(r >= 3 for r in ratios), "of", len(ratios))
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
    print("Writer decision", "reject" if failures else "passed the full timing checks")
    for group in (("original",), ("reordered",), ("original", "reordered")):
        for op in ("fresh", "reuse", "length"):
            keys = [k for k in tables[""]["current"] if k.endswith("/" + op)]
            assert len(keys) == 52
            missed = {}
            for label in ("base", "repeat", "trial"):
                missed[label] = {k for k in keys if misses(samples, k, label, group)}
            missed["both baselines"] = missed["base"] | missed["repeat"]
            for label, lost in missed.items():
                names = [k.split("/")[0] for k in keys if k in lost]
                print("+".join(group), op, label, "3x in all blocks", 52-len(lost), "of 52. Misses", *names)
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
