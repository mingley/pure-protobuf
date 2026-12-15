"""Check and replay PK-18ab using only the Python standard library."""
import argparse
from collections import Counter
import csv
import hashlib
from pathlib import Path
from statistics import median
import sys

from capture import ARMS, CPUS, FILES, INPUTS
from controls import PIN, shared

HERE = Path(__file__).resolve().parent
SHAPES = {"channelz": (51, 152, 0), "grpc": (14, 44, 0), "legacy": (91, 484, 9), "google": (199, 1126, 24)}
HASHES = {
    "channelz": "6d98988c447a7997d18dfea7d79e2c0f784f326cf9f677cef361f3520e438e6d",
    "grpc": "6a5ae22947bcf1db390ef20c7fe5f565e1b596b932e58c48da572a0c75dfb961",
    "legacy": "e9c9c4051981e478bd6983ad52f4cdc1272fc4d7f4750717ac29b33d625d8763",
    "google": "03b4f586925bb91792337b844fa50f5a623232603b83eecf2e31fb6f0700c40a",
}


def read(folder):
    data = shared["load"](folder / "measurements.json.gz")
    path = folder / "controls.json.gz"
    controls = shared["load"](path)
    assert data["source"] == PIN and controls["programs"] == {k: [PIN, k] for k in ("native", "peer")}
    assert data["sha256"][path.name] == hashlib.sha256(path.read_bytes()).hexdigest()
    assert all(data["sha256"][s + ".fds"] == HASHES[s] for s in FILES)
    assert data["sha256"]["probe/Cargo.lock"] == controls["sha256"]["probe/Cargo.lock"]
    return data, controls


def inventory(data):
    assert set(data["memory"]) == set(INPUTS)
    for s in INPUTS:
        a, b = data["memory"][s]
        assert a == b
        pools, records = a["pools"], a["layout"]
        roots = {name: n for kind, name, n, *_ in records if kind == "root"}
        assert len(roots) == sum(row[0] == "root" for row in records)
        if s in FILES:
            expected = {"file", "register"} if s == "google" else {"file", "register", "peer"}
            assert set(pools) == expected
            fields = pools["file"]["fields"]
            assert all(p["fields"] == fields for p in pools.values())
            assert (len(roots), sum(roots.values()), sum(len(e) for _, e in fields.values())) == SHAPES[s]
            assert roots == {name: len(nums) + len(ext) for name, (nums, ext) in fields.items()}
            assert all(len(set(nums + ext)) == roots[name] for name, (nums, ext) in fields.items())
            for arm, pool in pools.items():
                calls, requested, held, after_drop = pool["first"]
                assert calls > 0 and requested >= held > 0 and 0 <= after_drop <= held
                if arm == "file":
                    assert after_drop == held and pool["repeat"] == [0, 0, 0, 0]
                else:
                    assert pool["repeat"][2:] == [held - after_drop, 0]
        else:
            assert not pools and list(roots.values()) == [3 if s == "collision" else int(s)]
        for kind, name, count, maps, flat in records:
            assert kind in ("root", "link") and roots[name] == count
            assert len(maps) == len(flat) == 3 and min(maps + flat) >= 0
            yield (s, kind, name, count, *maps, *flat)


def rows(data):
    assert set(data["costs"]) == set(INPUTS) and set(data["trials"]) == set(CPUS)
    for cpu, trial in data["trials"].items():
        blocks = trial["blocks"]
        assert len(blocks) == 4 and all(set(b) == set(INPUTS) for b in blocks)
        for s, arms in data["costs"].items():
            cases = {"missing-name", "missing-number"}
            if s != "0":
                cases.update(("proto", "json", "number"))
            if s in ("legacy", "google", "collision"):
                cases.update(("alias", "bracket"))
            if s == "collision":
                cases.add("collision")
            assert set(arms) == set(ARMS)
            for arm, items in arms.items():
                assert set(items) == cases and all(set(b[s][arm]) == cases for b in blocks)
                for key, (n, ir, requests, size) in items.items():
                    assert 0 < n <= 4096 and n == arms["maps"][key][0] and ir > 0
                    if key == "number" and s in FILES:
                        assert n == SHAPES[s][1]
                    samples = [b[s][arm][key] for b in blocks]
                    assert all(k == n and c > 0 and 0 < lo <= hi for k, c, lo, hi in samples)
                    yield (s, key, arm, cpu, n, round(ir/4096, 2), requests/4096, size/4096,
                           round(median(t[1] for t in samples)/65536, 2),
                           median(t[2] for t in samples), median(t[3] for t in samples))


def parses(data):
    blocks = data["blocks"]
    assert len(blocks) == 4
    for readers in ("1", "4"):
        for arm in ("native", "peer"):
            assert set(data["cost"][arm]) == set(shared["CASES"])
            for key, (ir, calls, size) in data["cost"][arm].items():
                samples = [b[readers][arm][key] for b in blocks]
                count = int(readers) * (1024 if key.startswith("words") else 16384)
                assert all(n == count and min(row) > 0 and row[-1] >= row[-2]
                           for n, *row in samples)
                yield (key, arm, readers, round(ir/256, 2), calls, size,
                       round(median(t[1] for t in samples)/count, 2),
                       median(t[3] for t in samples), median(t[4] for t in samples))


def summary(data, controls, layouts, lookups, reads):
    print(controls["cpu"], controls["quota"], *controls["versions"])
    for label, trial in [*data["trials"].items(), ("Mixed", controls)]:
        print(label, "throttled µs", trial["end"]["throttled_usec"] - trial["start"]["throttled_usec"])
    print("Cold / reload. Requests, requested bytes, held bytes, held after drop.")
    for s in FILES:
        for arm, pool in data["memory"][s][0]["pools"].items():
            print(s, arm, *pool["first"], "/", *pool["repeat"])
    print("Descriptor copies. Root / link count, heap bytes in maps / flat, fields per root.")
    for s in INPUTS:
        copies = [r for r in layouts if r[0] == s]
        counts = Counter(r[3] for r in copies if r[1] == "root")
        roots = sum(counts.values())
        print(s, roots, len(copies)-roots, sum(sum(r[4:7]) for r in copies),
              sum(sum(r[7:]) for r in copies), dict(sorted(counts.items())))
    print("CPU ns per lookup. Maps / flat on CPUs 4 then 3. Instructions on CPU 4.")
    index = {(s, key, arm, cpu): row for s, key, arm, cpu, *row in lookups}
    for s, key, arm, cpu in index:
        if (arm, cpu) == ("maps", "4"):
            pair = [index[s, key, a, c] for c in CPUS for a in ARMS]
            print(s, key, *(r[4] for r in pair), "/", pair[0][1], pair[1][1])
    print("Unmodified parse controls. Input, reader, workers, one-reader instructions, calls, bytes, CPU ns, p50 and p99 ns.")
    for row in reads:
        if row[0] in ("one.8", "nested.8"):
            print(*row)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("enable Python assertions")
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--folder", type=Path, default=HERE)
    cli.add_argument("--csv", choices=("types", "lookups", "parses"))
    args = cli.parse_args()
    data, controls = read(args.folder)
    layouts, lookups, reads = list(inventory(data)), list(rows(data)), list(parses(controls))
    if args.csv:
        header, values = {
            "types": ("schema role type fields map_number map_proto map_json flat_number flat_proto flat_json", layouts),
            "lookups": ("schema case arm cpu keys ir requests bytes cpu_ns p50_ns p99_ns", lookups),
            "parses": ("case arm readers single_ir single_requests single_bytes cpu_ns p50_ns p99_ns", reads),
        }[args.csv]
        out = csv.writer(sys.stdout, lineterminator="\n")
        out.writerow(header.split())
        out.writerows(values)
    else:
        summary(data, controls, layouts, lookups, reads)
