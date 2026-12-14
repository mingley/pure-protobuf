"""Inspect the PK-18r trial records or extract one patch against 28015e7."""
import argparse
import gzip
import json
from results import STUDY, KEYS, SETS, direction, paired, read
from measure import orders


def inspect(label, trial):
    for suffix in ("", "-wide", "-suffix"):
        if (suffix or "primary") not in trial:
            continue
        ref = read(STUDY, "current" + suffix)
        data = trial[suffix or "primary"]
        assert data.keys() == ref.keys() and len(ref) == SETS[suffix]
        if label == "sized":
            assert data == read(STUDY, "checked" + suffix)
        for key, (size, ir, count, total) in data.items():
            n, old, c, b = ref[key]
            assert n == size and min(ir, old) > 0 and c >= count and b >= total
        change = {k: 100 * (v[1] / ref[k][1] - 1) for k, v in data.items()}
        peak = max(change, key=change.get)
        print(label + suffix, "over 1%", sum(v > 1 for v in change.values()),
              "worst", peak, f"{change[peak]:+.3f}%")
    primary = read(STUDY, "current")
    for name, rows in trial.get("minimal", {}).items():
        for row, order in zip(rows, orders(), strict=True):
            assert tuple(row) == order
            for stats in row.values():
                assert tuple(stats) == KEYS
                for key, stat in stats.items():
                    assert stat[0] == primary[key][0] and min(stat[1:]) > 0
        for key in KEYS:
            print(label, name, key, direction(rows, key), "CPU base/trial and repeat/trial",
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
