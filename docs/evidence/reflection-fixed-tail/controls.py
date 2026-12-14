"""Repeat the fixed-width comparison with both release builds and two input orders."""
import gzip
import json
import os
from pathlib import Path
import shutil
from statistics import median
import sys
from tempfile import TemporaryDirectory

if not __debug__ or sys.argv[1:] not in ([], ["--measure"], ["partial"], ["separate"]):
    sys.exit("usage: python3 -B controls.py [--measure | partial | separate]")

sides = ("current", "checked")
keys = ("words/length", "double/length", "one/reuse", "words-9/length", "double-9/length")
orders = (sides, sides[::-1], sides[::-1], sides) * 2
path = Path(__file__).resolve().with_name("controls.json.gz")
if sys.argv[1:] and sys.argv[1] != "--measure":
    path = path.with_name("controls-" + sys.argv[1] + ".json.gz")
elif sys.argv[1:]:
    root = Path.cwd()
    sys.path.insert(0, str(root))
    from timing import sample

    assert len(os.sched_getaffinity(0)) == 1
    path = root / path.name
    results = {}
    for swap in (False, True):
        with TemporaryDirectory(dir=root) as tmp:
            work = Path(tmp)
            for p in [*root.glob("*.bin"), root / "cases.fds"]:
                shutil.copy(p, work)
            other = {"words": "double", "double": "words"} if swap else {}
            for src, dest in other.items():
                shutil.copy(root / (src + ".bin"), work / (dest + ".bin"))
            for side in sides:
                for mode in ("1", "0"):
                    binary = side + "." + mode
                    os.link(root / binary, work / binary)
            os.chdir(work)
            for mode in ("0", "1"):
                label = ("swapped" if swap else "original") + "." + mode
                rounds = results[label] = []
                for order in orders:
                    run = {}
                    for side in order:
                        rows = sample(side, mode)
                        run[side] = {}
                        for key in keys:
                            name, op = key.split("/")
                            run[side][key] = rows[other.get(name, name) + "/" + op]
                    rounds.append(run)
                print("checked", label, flush=True)
            os.chdir(root)
    path.write_bytes(gzip.compress(json.dumps(results).encode(), mtime=0))

results = json.loads(gzip.decompress(path.read_bytes()))
costs = json.loads(path.with_name("current.json").read_text())
assert set(results) == {"original.0", "original.1", "swapped.0", "swapped.1"}
for label, runs in results.items():
    for run, order in zip(runs, orders, strict=True):
        assert tuple(run) == order
        for values in run.values():
            assert tuple(values) == keys
            for k, (size, n, cpu, elapsed, p50, p99) in values.items():
                assert size == costs[k][0] and [size, n] == run["current"][k][:2]
                assert min(cpu, elapsed, p50, n) > 0 and p99 >= p50
    for key in keys:
        ratios = [run["current"][key][2] / run["checked"][key][2] for run in runs]
        print(label, key, f"CPU previous / trial {median(ratios):.3f}",
              "wins", sum(x > 1 for x in ratios), "/", len(runs))
