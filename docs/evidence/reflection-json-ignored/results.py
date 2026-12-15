"""Validate saved measurements. Use --repeat for the clean rebuild and --csv for all rows."""
import argparse
import csv
from hashlib import sha256
from itertools import permutations
from pathlib import Path
from runpy import run_path
import sys

if not __debug__:
    raise SystemExit("Run without -O or PYTHONOPTIMIZE to enable measurement checks")

HERE = Path(__file__).resolve().parent
ENTRY = HERE.parent / "reflection-json-entry"
PRIOR = HERE.parent / "reflection-json-names"
reader = run_path(str(PRIOR / "results.py"))
ARMS, stats, load = reader["ARMS"], reader["stats"], reader["shared"]["load"]
SEEN = HERE.parent / "reflection-json-seen"
ROOT = HERE.parent / "reflection-json-root"
SOURCES = ["901a86211b382166135144f14c98df543fc90b1a", "55d06dcd4962f97236fef822f5d53ac0457a00cc"]

TRIAL = "e6aff8836218cd2b8666b7bb02f43bc06b121b43"


def targets(names):
    return {k for k in names if k.startswith(("skip-", "ignore-", "IgnoreUnknown"))
            or k in {"one", "many", "null-extra"}}


def check(data, trial=False):
    prev = load(ROOT / "data.json.gz")
    baseline = load(HERE / "baseline.json.gz")
    cases = (PRIOR / "cases.txt").read_bytes() + (ENTRY / "controls.txt").read_bytes()
    cases += (SEEN / "controls.txt").read_bytes()
    assert sha256(cases).hexdigest() == prev["inputs"]["cases.txt"]
    cases += (HERE / "controls.txt").read_bytes()
    expected = [s.split(" ", 5) for s in cases.decode().splitlines() if not s.startswith("#")]
    peers = {k for k, _, _, ours, theirs, _ in expected if ours == theirs != "err"}
    assert len(expected) == 62 and len(peers) == 49 and len(targets(peers)) == 27
    assert data["sources"] == ([SOURCES[0], TRIAL] if trial else SOURCES)
    assert data["inputs"] == {**prev["inputs"], "cases.txt": sha256(cases).hexdigest()}
    for kind in ("reads", "lookup"):
        for name, row in prev["trials"][0][kind]["after"].items():
            assert baseline[kind][name][1:] == row[1:]
    chosen = targets(peers)
    for arm in ARMS:
        assert data["outcomes"][arm] == {r[0]: r[4 if arm == "peer" else 3] for r in expected}
    assert [t["cpu"] for t in data["trials"]] == ["4", "3"]
    for t in data["trials"]:
        for kind, arms in (("reads", ARMS), ("lookup", ARMS[:2])):
            assert set(t[kind]) == set(arms)
            for arm in arms:
                names = set(data["outcomes"][arm])
                keys = set(reader["LOOKUPS"]) if kind == "lookup" else (
                    peers if arm == "peer" else names | {"parse." + k for k in names})
                assert t[kind][arm].keys() == keys
                for key, row in t[kind][arm].items():
                    assert row[0] > 0 and min(row[-2:]) >= 0
                    assert row[1:-2] == ([reader["LOOKUPS"][key]] if kind == "lookup" else [])
                    assert row[1:] == data["trials"][0][kind][arm][key][1:]
            for block, order in zip(t["blocks"], permutations(ARMS), strict=True):
                assert list(block[kind]) == [a for a in order if a in arms]
                for arm, times in block[kind].items():
                    assert times.keys() == t[kind][arm].keys()
                    for key, row in times.items():
                        assert min(row) > 0 and row[-2] <= row[-1]
                        assert (len(row), row[0]) == (
                            (4, reader["LOOKUPS"][key]) if kind == "lookup" else (5, 16384))
            for key, before in t[kind]["before"].items():
                assert before[1:] == baseline[kind][key][1:]
                after = t[kind]["after"][key]
                for idx in (0, -2, -1):  # Ir, requests, bytes
                    assert after[idx] * 100 <= before[idx] * 101, (t["cpu"], kind, key, idx)
                if kind == "reads" and key in chosen:
                    assert any(before[i] and after[i] * 100 <= before[i] * 98
                               for i in (0, -2)), (t["cpu"], key)


def report(data, full, trial):
    check(data, trial)
    out = csv.writer(sys.stdout, lineterminator="\n")
    if full:
        out.writerow("cpu stage case arm outcome cpu_ns wall_ns p50_ns p99_ns Ir requests bytes".split())
    for t in data["trials"]:
        if not full:
            print(f'CPU {t["cpu"]}        p50 ns before / after / peer   requests before / after / peer')
            for key in t["reads"]["peer"]:
                rows = [stats(t, "reads", arm, key) for arm in ARMS]
                print(f"{key:21}", *(f"{r[2]:>7.1f}" for r in rows), "    ", *(int(r[-2]) for r in rows))
            continue
        for kind in ("reads", "lookup"):
            for arm, records in t[kind].items():
                for key in records:
                    stage, name = kind, key.removeprefix("parse.")
                    if kind == "lookup":
                        value = "miss" if key.startswith("missing-") else "hit"
                    elif key != name:
                        stage, value = "parse", "err" if name == "FieldNameDuplicate" else "json"
                    else:
                        value = data["outcomes"][arm][key]
                    out.writerow([t["cpu"], stage, name, arm, value, *stats(t, kind, arm, key)])


def summary(folder, trial):
    samples = []
    for filename in ("data.json.gz", "repeat.json.gz"):
        data = load(folder / filename)
        check(data, trial)
        for placement in data["trials"]:
            for key in placement["reads"]["peer"]:
                samples.append((key, [stats(placement, "reads", arm, key) for arm in ARMS]))
    affected = targets(k for k, _ in samples)
    for title, group in (("ignored", True), ("other", False)):
        rows = [row for k, row in samples if (k in affected) == group]
        for other in (0, 2):
            print(title, "vs", ARMS[other], "lower / tied / higher")
            for i, name in ((0, "CPU"), (2, "p50"), (3, "p99"), (5, "requests")):
                delta = [row[1][i] - row[other][i] for row in rows]
                print(name, sum(x < 0 for x in delta), delta.count(0), sum(x > 0 for x in delta))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--folder", type=Path)
    cli.add_argument("--csv", action="store_true")
    cli.add_argument("--repeat", action="store_true")
    cli.add_argument("--summary", action="store_true", help="compare both builds by input category")
    cli.add_argument("--trial", action="store_true", help="use the first reader with the original map loop")
    args = cli.parse_args()
    folder = args.folder or (HERE / "trial" if args.trial else HERE)
    if args.summary:
        if args.csv or args.repeat:
            cli.error("--summary uses both builds and the compact format")
        summary(folder, args.trial)
    else:
        report(load(folder / ("repeat.json.gz" if args.repeat else "data.json.gz")), args.csv, args.trial)
