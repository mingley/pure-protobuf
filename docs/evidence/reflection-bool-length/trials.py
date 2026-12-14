"""Inspect the PK-18s trial records or extract one patch against 319e561."""
import argparse
import gzip
import json
from review import STUDY, KEYS, SETS, GUARDS, TARGETS, direction, misses, paired, read, validate
from measure import orders


def inspect(label, trial):
    for suffix in ("", "-wide", "-suffix", "-flags"):
        ref = read(STUDY, "current" + suffix)
        data = trial[suffix or "primary"]
        assert data.keys() == ref.keys() and len(ref) == SETS[suffix]
        if label == "short":
            assert data == read(STUDY, "checked" + suffix)
        for key, (size, ir, count, total) in data.items():
            n, old, c, b = ref[key]
            assert n == size and min(ir, old) > 0 and c >= count and b >= total
        change = {k: 100 * (v[1] / ref[k][1] - 1) for k, v in data.items()}
        peak = max(change, key=change.get)
        print(label + suffix, "over 1%", sum(v > 1 for v in change.values()),
              "worst", peak, f"{change[peak]:+.3f}%")
    primary = read(STUDY, "current")
    if "samples" in trial:
        validate(trial["samples"], primary)
        for op in ("fresh", "reuse", "length"):
            keys = [k for k in primary if k.endswith("/" + op)]
            for side in ("base", "trial"):
                hits = sum(not misses(trial["samples"], k, side, ("original", "reordered"))
                           for k in keys)
                print(label, "full", op, side, "3x in both orders", hits, "of", len(keys))
        for name, rows in trial["samples"].items():
            losses = [k for k in rows[0]["base"] if direction(rows, k) == "slower"]
            print(label, "full", name, "all CPU losses", losses)
            for key in TARGETS + GUARDS:
                if key in rows[0]["base"]:
                    print(label, "full", name, key, direction(rows, key), "CPU base, repeat, peer over trial",
                          *(f"{paired(rows, key, s, 'trial'):.3f}" for s in ("base", "repeat", "peer")))
    for name, rows in trial.get("minimal", {}).items():
        for row, order in zip(rows, orders(), strict=True):
            assert tuple(row) == order
            for stats in row.values():
                assert tuple(stats) == KEYS
                for key, stat in stats.items():
                    assert stat[0] == primary[key][0] and min(stat[1:]) > 0
        for key in KEYS:
            print(label, "screen", name, key, direction(rows, key), "CPU base/trial and repeat/trial",
                  *(f"{paired(rows, key, side, 'trial'):.3f}" for side in ("base", "repeat")))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    trials = json.loads(gzip.decompress((STUDY / "trials.json.gz").read_bytes()))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("patch", choices=list(trials), nargs="?")
    args = parser.parse_args()
    if args.patch:
        print(trials[args.patch]["patch"], end="")
    else:
        for label, trial in trials.items():
            inspect(label, trial)
