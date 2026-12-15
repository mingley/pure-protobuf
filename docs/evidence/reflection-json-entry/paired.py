"""Recheck the three persistent timing losses against another run of the baseline."""
import argparse
from itertools import permutations
import os
from pathlib import Path
from runpy import run_path
from statistics import median
from tempfile import TemporaryDirectory

from results import HERE, PRIOR, load

# Keep each reversed spelling or a similar, single-key input alongside the loss.
PAIRS = [("parse.conflict", "parse.backwards", "CPU", 1),
         ("parse.google-json", "parse.json", "p99", -1),
         ("FieldNameDuplicateDifferentCasing1", "FieldNameDuplicateDifferentCasing2", "p50", -2)]
ORDERS = list(permutations(("before", "after", "again"))) * 4


def capture(folder):
    run = run_path(str(PRIOR / "capture.py"))
    shared = run["shared"]
    names = {k.removeprefix("parse.") for pair in PAIRS for k in pair[:2]}
    cases = [s for s in Path("cases.txt").read_text().splitlines() if s.split()[0] in names]
    assert len(cases) == 6
    hashes = shared["hash_files"](["before/clocked", "after/clocked", "cases.txt"])
    data = load("data.json.gz")
    for name, h in hashes.items():
        assert data["binaries"].get(name, data["inputs"].get(name)) == h
    trials = []
    with TemporaryDirectory(dir=folder) as tmp:
        for name in ("grpc.fds", "legacy.fds"):
            (Path(tmp) / name).symlink_to(folder / name)
        os.chdir(tmp)
        for cpu in ("4", "3"):
            t = dict(cpu=cpu, start=shared["counters"](), blocks=[])
            for i, order in enumerate(ORDERS):
                pos = (i + i // 6) % len(cases)
                Path("cases.txt").write_text("\n".join(cases[pos:] + cases[:pos]) + "\n")
                block = {}
                for label in order:
                    exe = folder / ("before" if label == "again" else label) / "clocked"
                    block[label] = run["timed"](cpu, str(exe), "reverse" if i % 2 else "forward")
                t["blocks"].append(block)
            t["end"] = shared["counters"]()
            trials.append(t)
        os.chdir(folder)
    shared["save"]("paired.json.gz", dict(hashes=hashes, trials=trials))


def report(data):
    assert [t["cpu"] for t in data["trials"]] == ["4", "3"]
    for t in data["trials"]:
        print("CPU", t["cpu"], "throttled periods",
              t["end"]["nr_throttled"] - t["start"]["nr_throttled"])
        for case, control, label, index in PAIRS:
            for key in (case, control):
                for name in ("after", "again"):
                    ratios = []
                    for order, b in zip(ORDERS, t["blocks"], strict=True):
                        assert tuple(b) == order
                        ratios.append(b[name][key][index] / b["before"][key][index])
                    print(key, label, name, f"{median(ratios)-1:+.1%}",
                          sum(x > 1.01 for x in ratios), "of", len(ratios), "over 1%")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--capture", type=Path)
    cli.add_argument("--trial", action="store_true")
    args = cli.parse_args()
    root = args.capture.resolve() if args.capture else HERE
    if args.capture:
        os.chdir(root)
        capture(root)
    name = "trial-paired" if args.trial and not args.capture else "paired"
    data = load(root / (name + ".json.gz"))
    original = "data" if args.capture else ("trial" if args.trial else "repeat")
    reference = load(root / (original + ".json.gz"))
    for path, digest in data["hashes"].items():
        assert reference["binaries"].get(path, reference["inputs"].get(path)) == digest
    report(data)
