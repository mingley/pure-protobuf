"""Probe one element and a 128-byte payload with the same 28-case binaries."""
from itertools import permutations
import json
from pathlib import Path
import shutil
from statistics import median
import subprocess
import sys

study = Path(__file__).resolve().parent
prior = study.parent / "reflection-packed-20261213"
keys = [f"{kind}/{mode}" for kind in ("words", "double") for mode in ("fresh", "reuse")]
sides = ("base", "trial", "peer")


def capture(build, name, words, readings):
    # Change only the two canonical inputs. Keep the other 24 cases in the
    # process so the probe and order stay identical to the 256-element run.
    work = build / name
    work.mkdir()
    for pattern in ("*.cpu", "*.alloc", "*.bin", "cases.fds", "cases.proto", "flame.py"):
        for path in build.glob(pattern):
            shutil.copy(path, work)
    for key, text in [("words", [f"words: {i}" for i in range(words)]),
                      ("double", [f"readings: {x}" for x in
                                  ([1.5, -0.0, -0.25, 0.125] * 4)[:readings]])]:
        wire = subprocess.check_output(["protoc", "cases.proto", "--encode=study.Samples"],
                                       cwd=work, input=("\n".join(text) + "\n").encode())
        (work / f"{key}.bin").write_bytes(wire)

    def run(script, *args):
        subprocess.run([sys.executable, "-B", prior / script, *args], cwd=work, check=True,
                       stdout=subprocess.DEVNULL)

    costs = {}
    for side in sides:
        if side == "peer":
            run("costs.py", "base", "peer", side)
        else:
            run("costs.py", side, "native", side)
        rows = json.loads((work / f"{side}.json").read_text())
        costs[side] = {key: rows[key] for key in keys}
    times = []
    for filename, args in [("runs", []), ("repeat", ["repeat"])]:
        run("study.py", "capture", *args)
        runs = json.loads((work / f"{filename}.json").read_text())
        times.append([{side: {k: block[side][k] for k in keys} for side in block} for block in runs])
    return {"costs": costs, "times": times}


if len(sys.argv) == 2:
    build = Path(sys.argv[1]).resolve()
    results = {"single": capture(build, "single", 1, 1),
               "prefix": capture(build, "prefix", 32, 16)}
    (build / "sizes.json").write_text(json.dumps(results) + "\n")
elif len(sys.argv) == 1:
    results = json.loads((study / "sizes.json").read_text())
else:
    sys.exit("usage: sizes.py [fresh replay directory]")

print("input case Ir change alloc B/T/P CPU B/T CPU P/T elapsed P/T p50 P/T p99 P/T")
failed = []
for name in ("single", "prefix"):
    costs, captures = results[name]["costs"], results[name]["times"]
    assert len(captures) == 2
    for key in keys:
        size = 131 if name == "prefix" else (6 if key.startswith("words") else 10)
        for side in sides:
            length, instructions, calls, requested = costs[side][key]
            assert size == length and instructions > 0 and requested >= calls >= 0
        _, before, requests, amount = costs["base"][key]
        _, after, trial_requests, trial_amount = costs["trial"][key]
        if (100 * after > 101 * before or trial_requests > requests or trial_amount > amount):
            failed.append((name, key))
        for runs in captures:
            assert [tuple(block) for block in runs] == list(permutations(sides))
            for block in runs:
                for rows in block.values():
                    length, n, cpu, elapsed, p50, p99 = rows[key]
                    assert length == size and n == min(60_000, 3_000_000 // (size + 32))
                    assert cpu > 0 and elapsed > 0 and 0 < p50 <= p99

        def ratios(side, col):
            return "/".join(f"{median(r[side][key][col] / r['trial'][key][col] for r in runs):.3f}"
                            for runs in captures)

        ir = costs["trial"][key][1] / costs["base"][key][1] - 1
        alloc = "/".join(str(costs[s][key][2]) for s in sides)
        print(name, key, f"{ir:+.2%}", alloc, ratios("base", 2),
              *(ratios("peer", col) for col in range(2, 6)))
if failed:
    sys.exit(f"failed size controls: {failed}")
print("All eight size controls pass the 1% Ir and allocation checks.")
