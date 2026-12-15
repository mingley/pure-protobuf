"""Validate saved measurements. Use --repeat for the clean rebuild and --csv for all rows."""
import argparse
import csv
from hashlib import sha256
from itertools import permutations
import json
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
SOURCES = ["d7ab46afafe8914af38e2fdad2072658fa15873e", "e6a00458238cdb8c6df638000d3e35e50da0bd2a"]
TRIAL = "5f12389edce48d9aaa6963eb56fd8bc1d0e31675"


def saved_sets(key):
    if key.startswith(("parse.", "known-", "IgnoreUnknown")) or key in {
        "empty", "sparse", "FieldNameDuplicate"
    }:
        return 0
    # One child in addition to the parent. The other alias order starts
    # with an empty child, so it only saves the parent's set.
    if key in {"nested", "child", "google-nested", "reject-child", "FieldNameDuplicateDifferentCasing2"}:
        return 2
    return 1


def check(data, trial=False):
    prev = load(ENTRY / "data.json.gz")
    baseline = load(HERE / "baseline.json.gz")
    cases = (PRIOR / "cases.txt").read_bytes() + (ENTRY / "controls.txt").read_bytes()
    cases += (HERE / "controls.txt").read_bytes()
    expected = [s.split(" ", 5) for s in cases.decode().splitlines() if not s.startswith("#")]
    peers = {k for k, _, _, ours, theirs, _ in expected if ours == theirs != "err"}
    # The target is a successful one-key read. Also require the exact
    # allocation change on wider, ignored and rejected inputs.
    single = {k for k, _, _, ours, _, raw in expected
              if ours != "err" and len(json.loads(raw)) == 1 and saved_sets(k)}
    assert len(expected) == 46 and len(peers) == 33 and len(single) == 19
    assert data["sources"] == ([SOURCES[0], TRIAL] if trial else SOURCES)
    assert data["inputs"] == {**prev["inputs"], "cases.txt": sha256(cases).hexdigest()}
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
                assert after[0] * 100 <= before[0] * 101, (t["cpu"], kind, key, "instructions")
                n = saved_sets(key) if kind == "reads" else 0
                delta = (before[-2] - after[-2], before[-1] - after[-1])
                if not trial and key.removeprefix("parse.") == "FieldNameDuplicate":
                    # Invalid JSON no longer formats an error string that gets dropped.
                    assert delta == (3, 126), delta
                else:
                    assert delta == (n, 56 * n), (t["cpu"], kind, key, delta)
                if kind == "reads" and key in single:
                    assert after[-2] * 100 <= before[-2] * 98, key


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


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--folder", type=Path)
    cli.add_argument("--trial", action="store_true")
    cli.add_argument("--csv", action="store_true")
    cli.add_argument("--repeat", action="store_true")
    args = cli.parse_args()
    folder = args.folder or (HERE / "trial" if args.trial else HERE)
    report(load(folder / ("repeat.json.gz" if args.repeat else "data.json.gz")), args.csv, args.trial)
