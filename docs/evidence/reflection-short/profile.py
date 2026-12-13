"""Measure the 256-write batch, not fixture generation or validation."""
import json
from pathlib import Path
from subprocess import check_output
import sys


def profile(label):
    implementation = "peer" if label == "peer" else "native"
    binary = "current" if label == "peer" else label
    output = check_output([
        "valgrind", "--tool=callgrind", "--quiet", "--read-inline-info=yes",
        "--compress-pos=no", "--compress-strings=no", "--separate-callers=12",
        "--dump-before=reflection_screen::batch", "--dump-after=reflection_screen::batch",
        f"--callgrind-out-file={label}.cg", f"./{binary}.1", implementation, "cost",
    ], text=True)
    metered = check_output([f"./{binary}.alloc", implementation, "alloc"], text=True)
    costs = {}
    for i, (row, alloc) in enumerate(zip(output.splitlines(), metered.splitlines(), strict=True), 1):
        key, size = row.split()
        name, length, calls, requested = alloc.split()
        assert (name, length) == (key, size) and key not in costs
        lines = Path(f"{label}.cg.{2*i}").read_text().splitlines()
        assert "desc: Trigger: --dump-after=reflection_screen::batch" in lines and "events: Ir" in lines
        total, = (int(line.split()[-1]) for line in lines if line.startswith("summary: "))
        assert total > 0
        costs[key] = [int(size), total, int(calls), int(requested)]
    assert len(costs) == 117
    Path(f"{label}.json").write_text(json.dumps(costs) + "\n")
    print(label, costs["several/reuse"], flush=True)


if __name__ == "__main__":
    for side in sys.argv[1:]:
        profile(side)
