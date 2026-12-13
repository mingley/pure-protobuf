"""Measure one independent batch per row, excluding parse, allocation setup and checks."""
import json
import subprocess
import sys
from pathlib import Path

label, side, output = sys.argv[1:]
assert side in ("native", "peer")
cmd = [f"./{label}.cpu", side, "cost"]
text = subprocess.check_output([
    "valgrind", "--tool=callgrind", "--quiet", "--compress-pos=no", "--compress-strings=no",
    "--separate-callers=12", "--dump-before=reflection_screen::batch",
    "--dump-after=reflection_screen::batch", f"--callgrind-out-file={output}.cg", *cmd,
], text=True)
alloc = subprocess.check_output([f"./{label}.alloc", side, "alloc"], text=True)
costs = {}
for i, (row, metered) in enumerate(zip(text.splitlines(), alloc.splitlines(), strict=True), 1):
    name, size = row.split()
    key, length, requests, requested = metered.split()
    assert name == key and size == length
    lines = Path(f"{output}.cg.{2*i}").read_text().splitlines()
    assert "desc: Trigger: --dump-after=reflection_screen::batch" in lines and "events: Ir" in lines
    total, = [int(line.split()[-1]) for line in lines if line.startswith("summary: ")]
    assert total > 0
    costs[name] = [int(size), total, int(requests), int(requested)]
    if key == "ids/reuse":
        subprocess.run(["python3", "-B", "flame.py", f"{output}.cg.{2*i}"], check=True)
        Path(f"{output}.cg.svg").rename(f"{output}.svg")
assert len(costs) == 28
Path(f"{output}.json").write_text(json.dumps(costs, indent=None) + "\n")
