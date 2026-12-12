"""Replay or collect the isolated length-traversal trial on generated Id messages."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
from random import Random
from statistics import median
from subprocess import check_output

HERE = Path(__file__).resolve().parent
# Bytes for exactly 1024 edits, including tags. The mix visits each residue
# modulo 1024 once before taking the width modulo ten.
EDIT = {"one": 2048, "three": 4096, "ten": 11264, "mix": sum(2 + i % 10 for i in range(1024))}
TAIL = {"none": 4, "one": 7, "many": 100, "groups": 36}
CALL_SHAPES = ("none", "one", "many")
CASES = {
    **{f"choices {op} {shape}": size if op != "reuse" else 0
       for shape, size in EDIT.items() for op in ("direct", "sized", "reuse")},
    **{f"base {op} {w}": 1024 * (1 + w) if op in ("owned", "scalar") else 0
       for w in (1, 2, 3) for op in ("setsize", "scalar", "owned", "buffer", "setbuffer")},
    **{f"unknown {op} {shape}": 1024 * size if op == "owned" else 0
       for shape, size in TAIL.items() for op in ("size", "owned", "reused")},
}


def iterations(case):
    driver, op, shape = case.split()
    if driver == "unknown" and shape in ("many", "groups", "nested"):
        return 64 * 1024
    return (2048 if op in ("size", "setsize") else 512) * 1024


def order(cpus):
    # Each version takes every position once on each CPU, twice for two arms.
    if len(cpus) != 3 or len(set(cpus)) != 3:
        raise ValueError("expected three distinct logical CPUs")
    rng = Random(32014)
    for cpu in cpus:
        arms = {}
        for case in CASES:
            options = [0, 1] if case.startswith("unknown ") else [0, 1, 2, 3]
            rng.shuffle(options)
            arms[case] = options
        for i in range(4):
            cases = list(CASES)
            rng.shuffle(cases)
            for case in cases:
                options = arms[case]
                j = i % len(options)
                yield cpu, case, options[j:] + options[:j]


def command(case, arm, mode, n):
    driver, op, shape = case.split()
    prefix = "trial-" if arm % 2 else ""
    peer = [] if driver == "unknown" else ["prost" if arm >= 2 else "pbrs"]
    return [f"./{prefix}{driver}.{mode}", *peer, op, shape, str(n)]


def binary_names():
    return {prefix + driver + "." + mode
            for prefix in ("", "trial-") for driver in ("base", "choices", "unknown")
            for mode in ("cpu", "alloc")}


def hashes():
    return {p: sha256(Path(p).read_bytes()).hexdigest() for p in sorted(binary_names())}


def measure():
    cpus = sorted(os.sched_getaffinity(0))[-3:]
    start = hashes()
    times = {case: [] for case in CASES}
    alloc = {}
    for cpu, case, sequence in order(cpus):
        os.sched_setaffinity(0, {cpu})
        row = [None] * len(sequence)
        for arm in sequence:
            cmd = command(case, arm, "cpu", iterations(case))
            row[arm] = list(map(int, check_output(cmd, text=True).strip().split(",")[:2]))
            if case not in alloc:
                check_output(command(case, arm, "cpu", 3))
        times[case].append(row)
        if case not in alloc:
            alloc[case] = []
            for arm in range(len(sequence)):
                cmd = command(case, arm, "alloc", 1024)
                alloc[case].append([list(map(int, check_output(cmd, text=True).strip().split(",")[2:]))
                                    for _ in range(2)])
    if hashes() != start:
        raise ValueError("binary changed during collection")
    return dict(cpus=cpus, hashes=start, times=times, alloc=alloc)


def report(data):
    if data["times"].keys() != CASES.keys() or data["alloc"].keys() != CASES.keys():
        raise ValueError("incomplete cases")
    if data["hashes"].keys() != binary_names() or any(
            len(value) != 64 or len(bytes.fromhex(value)) != 32 for value in data["hashes"].values()):
        raise ValueError("missing or invalid binary fingerprints")
    if len(set(data["cpus"])) != 3 or len(data["cpus"]) != 3:
        raise ValueError("invalid CPU list")
    print("driver op input | CPU ns | wall ns | trial CPU/wall wins out of 12")
    for case, size in CASES.items():
        arms = 2 if case.startswith("unknown ") else 4
        rows = data["times"][case]
        if len(rows) != 12 or any(len(row) != arms or any(
                len(pair) != 2 or any(type(v) is not int or v <= 0 for v in pair)
                for pair in row) for row in rows):
            raise ValueError(f"{case} bad timing samples")
        if data["alloc"][case] != [[[1024 if size else 0, size]] * 2] * arms:
            raise ValueError(f"{case} allocation mismatch")
        metrics = [" ".join(f"{median(row[a][i] for row in rows) / iterations(case):.2f}"
                            for a in range(arms)) for i in (0, 1)]
        wins = [sum(row[1][i] < row[0][i] for row in rows) for i in (0, 1)]
        print(case, *metrics, f"{wins[0]}/{wins[1]}", sep=" | ")


def field_calls(binary):
    # Subtract two loop counts so process startup, checks and warmups cancel.
    from tempfile import TemporaryDirectory

    result = {}
    with TemporaryDirectory() as temp:
        trace = Path(temp) / "calls"
        for shape in CALL_SHAPES:
            result[shape] = []
            for count in (1024, 2048):
                check_output(["valgrind", "--quiet", "--tool=callgrind", "--compress-strings=no",
                              "--compress-pos=no", f"--callgrind-out-file={trace}",
                              "./" + binary, "size", shape, str(count)])
                rows = iter(trace.read_text().splitlines())
                total = 0
                for line in rows:
                    if line.startswith("cfn=") and "pbrs::wire::UnknownField" in line and (
                            "encoded_len" in line or "fields_len" in line):
                        total += int(next(rows).split()[0].removeprefix("calls="))
                result[shape].append(total)
    return result


def verify(result):
    import runpy

    report(result)
    print("Profile | instructions per edit | writer | malloc + free")
    for label, prefix in (("stock", ""), ("trial", "trial-")):
        profile = result[label]
        n = profile["iterations"]
        for binary in ("choices.cpu", "base.cpu"):
            if profile["binaries"][prefix + binary] != result["hashes"][prefix + binary]:
                raise ValueError("profile binary mismatch")
        cases = {f"{p}-{op}" for p in ("pbrs", "prost") for op in ("direct", "sized", "scalar")}
        if n != 102400 or profile["rows"].keys() != cases:
            raise ValueError("unexpected profile cases")
        for case, row in sorted(profile["rows"].items()):
            lo, hi = row["totals"]
            c = row["counts"]
            if (c.keys() != {"writer", "outside", "malloc", "free"} or min(c.values()) <= 0
                    or hi - lo != sum(c.values()) + row["residual"] or abs(row["residual"]) >= n / 100):
                raise ValueError(f"{case} instruction counts do not balance")
            print(label, case, f"{(hi - lo) / n:.3f}", c["writer"] / n, (c["malloc"] + c["free"]) / n)
        key = "base" if label == "stock" else "candidate"
        for mode in ("cpu", "alloc"):
            if result["unknown"]["binaries"][key + "/" + mode] != result["hashes"][prefix + "unknown." + mode]:
                raise ValueError("unknown-field binary mismatch")
        calls = result["calls"][label]
        if calls.keys() != set(CALL_SHAPES) or any(
                len(pair) != 2 or not 0 <= pair[0] <= pair[1] or (pair[1] - pair[0]) % 1024
                for pair in calls.values()):
            raise ValueError("invalid length traversal counts")
        counts = [(calls[s][1] - calls[s][0]) / 1024 for s in CALL_SHAPES]
        print(label, "length traversal calls", dict(zip(CALL_SHAPES, counts, strict=True)))
    check = runpy.run_path(str(HERE.parent / "unknown-encode-20261212" / "unknown.py"))
    check["report"](result["unknown"])


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--run", action="store_true", help="collect a fresh comparison in the build directory")
    cli.add_argument("--groups", action="store_true", help="include the nested-group experiment")
    args = cli.parse_args()
    if args.groups:
        CALL_SHAPES += ("groups", "nested")
        # Both group inputs have 32 unknown bytes plus a four-byte ID.
        for operation in ("size", "owned", "reused"):
            CASES[f"unknown {operation} nested"] = CASES[f"unknown {operation} groups"]
    if args.run:
        result = measure()
        result["calls"] = {"stock": field_calls("unknown.cpu"), "trial": field_calls("trial-unknown.cpu")}
        for name in ("stock", "trial"):
            result[name] = json.loads(Path(name, "results.json").read_text())
        result["unknown"] = json.loads(Path("follow/unknown.json").read_text())
        with Path("comparison.json").open("x") as out:
            json.dump(result, out, separators=(",", ":"))
            out.write("\n")
        verify(result)
    else:
        for trial in (("group",) if args.groups else ("size", "loop")):
            print(trial)
            verify(json.loads((HERE / f"{trial}.json").read_text()))
