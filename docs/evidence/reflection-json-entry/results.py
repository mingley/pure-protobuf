"""Check both source revisions and the instruction and allocation guard. Use --csv for every arm."""
import argparse
import csv
from hashlib import sha256
from itertools import permutations
from pathlib import Path
from runpy import run_path
import sys

HERE = Path(__file__).resolve().parent
PRIOR = HERE.parent / "reflection-json-names"
reader = run_path(str(PRIOR / "results.py"))
load, stats = reader["shared"]["load"], reader["stats"]
ARMS = reader["ARMS"]
SOURCES = ["1d232a6ef5681e4348efe374b1653f8c8c9a7490", "59acf04910ae37b75d967bcca1d5762a89a994ed"]
ALIAS = "0763b1e9b0028a1f30428b34acd050a94435bf21"
TRIAL = "fffe90cc8bc5493553e586dee23199e26c0ccf29"
TARGETS = {"many"} | {f"{kind}-{n}-{order}" for kind in ("known", "ignore")
                      for n in (8, 16) for order in ("asc", "desc")}


def check(data, source=None):
    old = load(PRIOR / "data.json.gz")
    base = load(HERE / "baseline.json.gz")
    for kind in ("reads", "lookup"):
        assert base[kind] == old["trials"][0][kind]["after"]
    cases = (PRIOR / "cases.txt").read_bytes() + (HERE / "controls.txt").read_bytes()
    assert data["sources"] == [SOURCES[0], source or SOURCES[1]]
    assert data["inputs"] == dict(old["inputs"], **{"cases.txt": sha256(cases).hexdigest()})
    expected = [s.split(" ", 5) for s in cases.decode().splitlines() if not s.startswith("#")]
    pairs = {r[0] for r in expected if r[3] == r[4] != "err"}
    assert len(expected) == 40 and len(pairs) == 27 and TARGETS <= pairs
    for arm in ARMS:
        assert data["outcomes"][arm] == {r[0]: r[4 if arm == "peer" else 3] for r in expected}
    assert [t["cpu"] for t in data["trials"]] == ["4", "3"]
    for t in data["trials"]:
        for kind, arms in (("reads", ARMS), ("lookup", ARMS[:2])):
            assert set(t[kind]) == set(arms)
            for arm in arms:
                keys = set(data["outcomes"][arm])
                if kind == "lookup":
                    keys = set(reader["LOOKUPS"])
                elif arm == "peer":
                    keys = pairs
                else:
                    keys |= {"parse." + k for k in keys}
                assert t[kind][arm].keys() == keys
                for name, row in t[kind][arm].items():
                    assert row[0] > 0 and min(row[-2:]) >= 0
                    assert row[1:-2] == ([reader["LOOKUPS"][name]] if kind == "lookup" else [])
                    assert row[1:] == data["trials"][0][kind][arm][name][1:]
            for block, order in zip(t["blocks"], permutations(ARMS), strict=True):
                assert list(block[kind]) == [a for a in order if a in arms]
                for a in arms:
                    assert block[kind][a].keys() == t[kind][a].keys()
                    for key, row in block[kind][a].items():
                        assert min(row) > 0 and row[-2] <= row[-1]
                        if kind == "lookup":
                            assert len(row) == 4 and row[0] == reader["LOOKUPS"][key]
                        else:
                            assert len(row) == 5 and row[0] == 16384


def guard(t):
    for kind in ("reads", "lookup"):
        for key, before in t[kind]["before"].items():
            after = t[kind]["after"][key]
            for label, i in (("instructions", 0), ("requests", -2), ("bytes", -1)):
                if 100 * after[i] > 101 * before[i]:
                    yield kind, key, label, "regression"
            if kind == "reads" and key.removeprefix("parse.") in TARGETS:
                if 100 * after[0] > 98 * before[0]:
                    yield kind, key, "instructions", "below target"


def report(path, full, source=None):
    data = load(path)
    check(data, source)
    out = csv.writer(sys.stdout, lineterminator="\n")
    if full:
        out.writerow("cpu stage case arm outcome cpu_ns wall_ns p50_ns p99_ns Ir requests bytes".split())
    problems = []
    for t in data["trials"]:
        problems.extend((t["cpu"], *row) for row in guard(t))
        if full:
            for kind in ("reads", "lookup"):
                for a, records in t[kind].items():
                    for key in records:
                        if kind == "lookup":
                            stage, name = kind, key
                            outcome = "miss" if key.startswith("missing-") else "hit"
                        elif key.startswith("parse."):
                            stage, name = "parse", key.removeprefix("parse.")
                            outcome = "err" if name == "FieldNameDuplicate" else "json"
                        else:
                            stage, name, outcome = kind, key, data["outcomes"][a][key]
                        out.writerow([t["cpu"], stage, name, a, outcome, *stats(t, kind, a, key)])
            continue
        print("CPU", t["cpu"], "throttled periods",
              t["end"]["nr_throttled"] - t["start"]["nr_throttled"])
        print("Complete reads               CPU ns before / after / peer    change in Ir")
        for key in t["reads"]["peer"]:
            b, a, p = [stats(t, "reads", arm, key) for arm in ARMS]
            print(f"{key:28} {b[0]:8.1f} {a[0]:8.1f} {p[0]:8.1f} {a[4]/b[4]-1:+10.2%}")
    if problems:
        raise SystemExit(f"Counter guard failed {problems}")
    if not full:
        print("All 18 instruction targets and 87 counter guards passed on both placements.")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--folder", type=Path, default=HERE)
    cli.add_argument("--csv", action="store_true")
    version = cli.add_mutually_exclusive_group()
    version.add_argument("--repeat", action="store_true")
    version.add_argument("--trial", action="store_true", help="entry change without the alias fix")
    version.add_argument("--alias", action="store_true", help="trial with just the alias fix")
    args = cli.parse_args()
    name = "repeat" if args.repeat else "data"
    if args.folder == HERE and (args.trial or args.alias):
        name = "trial" if args.trial else "alias"
    source = TRIAL if args.trial else ALIAS if args.alias else SOURCES[1]
    report(args.folder / (name + ".json.gz"), args.csv, source)
