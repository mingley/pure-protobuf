"""Inspect or remeasure the early screens for changes to the packed writer."""
import argparse
import warm
import held

folder = warm.HERE
parser = argparse.ArgumentParser(description=__doc__)
names = [p.stem for p in sorted((folder / "held").glob("*.patch"))]
parser.add_argument("--measure", choices=names, help="run in the trial's new/ directory")
args = parser.parse_args()
base = {}
for group in ("", "controls", "private"):
    base.update(held.load(folder / group / "old/work.json.gz"))

for name in [args.measure] if args.measure else names:
    rows = held.load(folder / "held" / f"{name}.json.gz")
    if args.measure:
        rows = dict(warm.suite.collect.profile(k) for k in rows)
    print(name, len(rows), "work checks")
    for key, row in rows.items():
        before, after = held.work(base[key]), held.work(row)
        if key.startswith(("shareshortagain9/", "sharewideagain5/", "lateagain9/", "shareshortfirst9/")):
            print(key, before, after, f"{after[0] / before[0] - 1:+.2%}")
        if any(y > x * 1.01 for x, y in zip(before, after)):
            print("Above the 1% ceiling", key)
