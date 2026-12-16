"""CPU samples for generated fixed64 replacements and C upb controls."""
from hashlib import sha256
from pathlib import Path
from runpy import run_path
import gzip
import json
import os
import random
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
C = run_path(str(HERE / "counts.py"))
EDITS, CONTROLS = C["EDITS"], C["CONTROLS"]
ARMS = ("base", "new", "generic", "typed")
BLOCKS = 16
ORDERS = ((0, 1, 3, 2), (1, 2, 0, 3), (2, 3, 1, 0), (3, 0, 2, 1))


def require(value, reason):
    if not value:
        raise ValueError(reason)


def jobs():
    for block in range(BLOCKS):
        cases = EDITS + CONTROLS
        random.Random(92883 + block).shuffle(cases)
        for n, op in cases:
            if (n, op) in EDITS:
                count = {1: 524288, 8: 524288, 256: 131072, 2048: 65536}[n]
                order = ORDERS[(block + EDITS.index((n, op))) % 4]
            else:
                count = 2048 if n == 256 else 8192
                order = (0, 1) if block % 2 else (1, 0)
            for arm in order:
                yield [block, n, op, count, ARMS[arm]]


def output(root, arm, n, op, count, target=None):
    binary = [root / arm / "time"] if arm in ARMS[:2] else [root / "edit-c", arm, root / "desc"]
    tail = [] if target is None else [target]
    fields = subprocess.check_output([*binary, root / f"data/f3-{n}", str(count), op, *tail], text=True)
    return list(map(int, fields.split()))


def verify(root):
    hashes = []
    for n, op in EDITS:
        for count in (0, 1, 17, 4099):
            paths = [root / (a + ".wire") for a in ARMS]
            for arm, path in zip(ARMS, paths):
                output(root, arm, n, op, count, path)
            require(len({p.read_bytes() for p in paths}) == 1, "wire mismatch")
            hashes.append([n, op, count, C["sha"](paths[0])])
    return hashes


def throttles():
    return int(dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())["nr_throttled"])


def capture(root):
    def hashes():
        return {p: C["sha"](root / p) for p in ("base/time", "new/time", "edit-c", "desc")}
    data = dict(wire=verify(root), hashes=hashes(), cpus=sorted(os.sched_getaffinity(0)),
                start=throttles(), rows=[])
    for job in jobs():
        b, n, op, count, arm = job
        data["rows"].append([job, output(root, arm, n, op, count)])
    data["end"] = throttles()
    require(data["hashes"] == hashes(), "changed binaries")
    with gzip.open(root / "timing.json.gz", "xt") as f:
        json.dump(data, f, separators=(",", ":"))


def expected_wire():
    pack = run_path(str(HERE.parent / "kernel-packed/cases.py"))["packed"]
    for n, op in EDITS:
        for count in (0, 1, 17, 4099):
            buf = bytearray(pack(3, n))
            start = len(buf) - n * 8
            # Only the last n updates of either loop can affect the output.
            for length in (8192, count):
                for i in range(max(0, length - n), length):
                    j = i % n if op == "cycle" else int(op)
                    offset = start + 8 * j
                    buf[offset:offset+8] = (i ^ 0x9e3779b97f4a7c15).to_bytes(8, "little")
            yield [n, op, count, sha256(buf).hexdigest()]


def check_parses(root):
    cases = run_path(str(HERE.parent / "kernel-packed/cases.py"))
    names = sorted(name for name, _ in cases["fixtures"]())
    before = {}
    for arm in ARMS[:2]:
        rows = (root / f"{arm}.jsonl").read_text().splitlines()
        seen = 0
        for case, line in zip(names, rows, strict=True):
            row = json.loads(line)
            ir = row.pop("instructions", None)
            require(row["case"] == case and row["op"] == "read", "parse order")
            if ir is not None:
                require(ir > 0, "empty profile")
                seen += 1
            if arm == "base":
                before[case] = row, ir
            else:
                old, count = before[case]
                require(old == row and (count is None) == (ir is None), "parse heap or coverage")
                require(ir is None or ir <= 1.01 * count, "parse regression")
        require(seen == 21, "parse profile coverage")


def measured(root=HERE):
    check_parses(root)
    with gzip.open(root / "timing.json.gz", "rt") as f:
        data = json.load(f)
    require(len(data["cpus"]) == 1 and data["end"] == data["start"], "affinity or throttling")
    require(len(set(data["hashes"].values())) == 4, "missing binaries")
    require(data["wire"] == list(expected_wire()), "wire checks")
    profiles = {}
    for arm in ARMS[:2]:
        meta = json.loads((root / arm / "counts.json").read_text())
        require(meta["time"] == data["hashes"][arm + "/time"], "profiled wrong build")
        for row, case in zip(meta["rows"], EDITS + CONTROLS, strict=True):
            n, op, count, total, heap = row
            require((n, op) == case and count == C["operations"](n, op) and total > 0, "profile")
            if case in EDITS:
                require(heap == [0, 0, 0], "allocation during replacement")
            if arm == "new":
                before, old = profiles[case]
                require(total <= 1.01 * before and old == heap, "regression")
            profiles[case] = (total, heap)
    costs = {case: [{} for _ in range(BLOCKS)] for case in EDITS + CONTROLS}
    for job, row in zip(jobs(), data["rows"], strict=True):
        b, n, op, count, arm = job
        actual, (ns, witness) = row
        require(actual == job and type(ns) is int and ns > 0, "timing order or value")
        if (n, op) in EDITS:
            require(witness == ((count - 1) ^ 0x9e3779b97f4a7c15), "last replacement")
        costs[n, op][b][arm] = ns / count
    return costs


def report(costs):
    for cases, extra in ((EDITS, True), (CONTROLS, False)):
        print("| Length | Operation | Before | After | Before / after | Wins |" +
              (" C generic | C typed | Typed / after |" if extra else ""))
        print("| ---: | --- | ---: | ---: | ---: | ---: |" + (" ---: | ---: | ---: |" if extra else ""))
        for n, op in cases:
            rows = costs[n, op]
            def cpu(key):
                return median(r[key] for r in rows)
            def ratio(key):
                return median(r[key] / r["new"] for r in rows)
            wins = sum(r["new"] < r["base"] for r in rows)
            c = f' {cpu("generic"):.2f} | {cpu("typed"):.2f} | {ratio("typed"):.3f}× |' if extra else ""
            label = f"set {op}" if op.isdigit() else op
            print(f'| {n} | {label} | {cpu("base"):.2f} | {cpu("new"):.2f} | '
                  f'{ratio("base"):.2f}× | {wins}/{BLOCKS} |{c}')
        print()


if __name__ == "__main__":
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE
    if sys.argv[2:] == ["--capture"]:
        capture(root)
    report(measured(root))
