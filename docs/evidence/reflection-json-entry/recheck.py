"""Rotate the order of inputs and binaries for timings that lost on both builds."""
import argparse
import os
from pathlib import Path
from runpy import run_path
from statistics import median
from tempfile import TemporaryDirectory

from results import HERE, PRIOR, load, stats

native = ("before", "after")
metrics = {"CPU": 0, "p50": 2, "p99": 3}
CONTROLS = [("reads", "many", "CPU"), ("reads", "many", "p99"),
            ("reads", "FieldNameDuplicate", "p50"), ("reads", "reject-one", "p50")]


def losses(trials):
    for kind in ("reads", "lookup"):
        for key in trials[0][kind]["before"]:
            pairs = [[stats(t, kind, arm, key) for arm in native] for t in trials]
            for name, index in metrics.items():
                if all(a[index] > b[index] * 1.01 for b, a in pairs):
                    yield kind, key, name


def capture(folder, names, original):
    run = run_path(str(PRIOR / "capture.py"))
    shared = run["shared"]
    inputs = (folder / "cases.txt").read_text().splitlines()
    cases = [s for s in inputs if s.split()[0] in names]
    assert len(cases) == len(names)
    digests = shared["hash_files"]([f"{a}/{bin}" for a in native for bin in ("clocked", "index-clocked")])
    assert all(original["binaries"][f] == h for f, h in digests.items())
    trials = []
    with TemporaryDirectory(dir=folder) as tmp:
        for f in ("legacy.fds", "google.fds", "grpc.fds"):
            (Path(tmp) / f).symlink_to(folder / f)
        os.chdir(tmp)
        for cpu in ("3", "4"):
            t = dict(cpu=cpu, start=shared["counters"](), blocks=[])
            for step in range(8):
                pos = step * len(cases) // 8
                Path("cases.txt").write_text("\n".join(cases[pos:] + cases[:pos]) + "\n")
                direction = "reverse" if step % 2 else "forward"
                order = native if step % 4 in (0, 3) else native[::-1]
                block = {}
                for kind, bin, args in (("reads", "clocked", (direction,)),
                                        ("lookup", "index-clocked", ("google", "maps"))):
                    block[kind] = {a: run["timed"](cpu, str(folder / a / bin), *args) for a in order}
                t["blocks"].append(block)
            t["end"] = shared["counters"]()
            trials.append(t)
            print("timed", cpu, flush=True)
        os.chdir(folder)
    shared["save"]("recheck.json.gz", dict(binaries=digests, trials=trials))


def report(first, second, recheck):
    flags = list(losses(first["trials"] + second["trials"]))
    for f, h in recheck["binaries"].items():
        assert second["binaries"][f] == h
    assert [t["cpu"] for t in recheck["trials"]] == ["3", "4"]
    for t in recheck["trials"]:
        assert len(t["blocks"]) == 8
        print("CPU", t["cpu"], "throttled periods",
              t["end"]["nr_throttled"] - t["start"]["nr_throttled"])
        for kind, key, label in dict.fromkeys(flags + CONTROLS):
            pos = {"CPU": 1, "p50": -2, "p99": -1}[label]
            b, a = [median(block[kind][arm][key][pos] for block in t["blocks"]) for arm in native]
            print(kind, key, label, f"{a/b-1:+.1%}")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--capture", type=Path, help="second build directory")
    args = cli.parse_args()
    folder = args.capture.resolve() if args.capture else HERE
    first = load(HERE / "data.json.gz")
    second = load(folder / ("data.json.gz" if args.capture else "repeat.json.gz"))
    if args.capture:
        os.chdir(folder)
        keys = {key.removeprefix("parse.") for kind, key, _ in losses(
            first["trials"] + second["trials"]) if kind == "reads"}
        keys.update(key for _, key, _ in CONTROLS)
        capture(folder, keys | {"zero", "many", "known-16-asc", "known-16-desc"}, second)
    report(first, second, load(folder / "recheck.json.gz"))
