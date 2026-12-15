"""Validate and summarize the two CPU placements. --csv prints every measured row."""
import argparse
import csv
from hashlib import sha256
from itertools import permutations
from pathlib import Path
from runpy import run_path
from statistics import median
import sys

HERE = Path(__file__).resolve().parent
shared = run_path(str(HERE.parent / "reflection-short-read/results.py"))
SOURCES = ["c4f80cc23d9b12bcce4544ee972e0626a6f03dcd", "0af156406729f703afc5d541c2cd1cacb7b5968b"]
ARMS = ("before", "after", "peer")
LOOKUPS = {"alias": 53, "bracket": 44, "json": 808, "missing-name": 199,
           "missing-number": 199, "number": 1126, "proto": 1121}


def check(data):
    assert data["sources"] == SOURCES
    for name, file in [("cases.txt", "cases.txt"), ("probe/Cargo.lock", "consumer.lock"),
                       ("probe/Cargo.toml", "consumer.toml")]:
        assert data["inputs"][name] == sha256((HERE / file).read_bytes()).hexdigest()
    assert data["inputs"]["grpc.fds"] == "6a5ae22947bcf1db390ef20c7fe5f565e1b596b932e58c48da572a0c75dfb961"
    assert data["inputs"]["google.fds"] == "03b4f586925bb91792337b844fa50f5a623232603b83eecf2e31fb6f0700c40a"
    assert data["inputs"]["legacy.fds"] == "e9c9c4051981e478bd6983ad52f4cdc1272fc4d7f4750717ac29b33d625d8763"
    cases = [s.split(" ", 5) for s in (HERE / "cases.txt").read_text().splitlines()
             if not s.startswith("#")]
    reads = {r[0] for r in cases}
    pairs = {r[0] for r in cases if r[3] == r[4] != "err"}
    assert len(reads) == len(cases) == 28 and len(pairs) == 15
    for a in ARMS:
        assert data["outcomes"][a] == {r[0]: r[4 if a == "peer" else 3] for r in cases}
    assert [t["cpu"] for t in data["trials"]] == ["4", "3"]
    for t in data["trials"]:
        for kind, arms in (("reads", ARMS), ("lookup", ARMS[:2])):
            assert set(t[kind]) == set(arms)
            for a in arms:
                keys = set(LOOKUPS) if kind == "lookup" else (
                    pairs if a == "peer" else reads | {"parse." + r for r in reads})
                assert set(t[kind][a]) == keys
                for name, row in t[kind][a].items():
                    assert row[0] > 0 and min(row[-2:]) >= 0
                    if kind == "lookup":
                        assert row[1:-2] == [LOOKUPS[name]]
                    else:
                        assert len(row) == 3
                    assert row[1:] == data["trials"][0][kind][a][name][1:]
            for block, order in zip(t["blocks"], permutations(ARMS), strict=True):
                assert list(block[kind]) == [a for a in order if a in arms]
                for a in arms:
                    assert block[kind][a].keys() == t[kind][a].keys()
                    for name, row in block[kind][a].items():
                        assert min(row) > 0 and row[-2] <= row[-1]
                        if kind == "lookup":
                            assert len(row) == 4 and row[0] == LOOKUPS[name]
                        else:
                            assert len(row) == 5 and row[0] == 16384
    return cases


def stats(t, kind, a, key):
    ir, *_, calls, size = t[kind][a][key]
    rows = [b[kind][a][key] for b in t["blocks"]]
    lookup = kind == "lookup"
    n = 65536 if lookup else 16384
    m = 4096 if lookup else 1
    return [round(median(r[1] for r in rows) / n, 2),
            "" if lookup else round(median(r[2] for r in rows) / n, 2),
            median(r[-2] for r in rows), median(r[-1] for r in rows),
            round(ir / (4096 if lookup else 256), 3), calls / m, size / m]


def report(path, full):
    data = shared["load"](path)
    cases = check(data)
    out = csv.writer(sys.stdout, lineterminator="\n")
    if full:
        out.writerow("cpu stage case arm outcome cpu_ns wall_ns p50_ns p99_ns Ir requests bytes".split())
    else:
        print(*data["sources"], data["model"], data["quota"])
        print("CPU ns per complete owned read, median of six batches on each CPU")
        print(f"{'case':28} {'before':>9} {'after':>9} {'peer':>9} {'peer/after':>11}")
    for t in data["trials"]:
        if full:
            for kind in ("reads", "lookup"):
                for a in t[kind]:
                    for key in t[kind][a]:
                        stage, name = kind, key
                        if key.startswith("parse."):
                            stage, name = "parse", key.removeprefix("parse.")
                            outcome = "err" if name == "FieldNameDuplicate" else "json"
                        elif kind == "reads":
                            outcome = data["outcomes"][a][key]
                        else:
                            outcome = "miss" if name.startswith("missing-") else "hit"
                        out.writerow([t["cpu"], stage, name, a, outcome, *stats(t, kind, a, key)])
            continue
        print("CPU", t["cpu"], "throttled periods",
              t["end"]["nr_throttled"] - t["start"]["nr_throttled"])
        wins = [0, 0, 0]
        for key, _, _, native, peer, _ in cases:
            if native == peer != "err":
                rows = [stats(t, "reads", a, key) for a in ARMS]
                x, y, z = [r[0] for r in rows]
                print(f"{key:28} {x:9.1f} {y:9.1f} {z:9.1f} {z/y:10.2f}x")
                for j, metric in enumerate((0, 2, 3)):
                    wins[j] += rows[2][metric] < rows[1][metric]
        print("Lower peer CPU / p50 / p99 out of 15", *wins)
    if not full:
        print("Excluded from comparisons (case, pbrs, peer)")
        for key, _, _, native, peer, _ in cases:
            if native != peer or native == "err":
                print(key, native, peer)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--folder", type=Path, default=HERE)
    cli.add_argument("--repeat", action="store_true", help="show the independent rebuild")
    cli.add_argument("--csv", action="store_true")
    args = cli.parse_args()
    report(args.folder / ("repeat.json.gz" if args.repeat else "data.json.gz"), args.csv)
