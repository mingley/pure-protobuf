"""Split each Callgrind batch into realloc and other instruction counts."""
import json
from pathlib import Path


def read_part(path):
    # Caller chains come from --separate-callers=12. Call records are
    # inclusive totals. Count only the exclusive records of each function.
    total = realloc = 0
    inside = call = False
    for line in path.read_text().splitlines():
        if line.startswith("fn="):
            inside = "realloc" in line[3:].split("'")
        if line.startswith("calls="):
            call = True
        if line and line[0].isdigit():
            if not call:
                _, amount = line.split()
                total += int(amount)
                if inside:
                    realloc += int(amount)
            call = False
    return total, realloc


out = {}
for folder in (Path("."), Path("late")):
    for name in ("current", "growth", "direct"):
        costs = json.loads((folder / f"{name}.json").read_text())
        for case in ("several-15/fresh", "several-16/fresh"):
            part = 2 * (1 + list(costs).index(case))
            total, realloc = read_part(folder / f"{name}.cg.{part}")
            assert total == costs[case][1] and realloc > 0
            suffix = "-last" if folder.name else ""
            out.setdefault(case, {})[name + suffix] = [realloc, total - realloc]
Path("realloc.json").write_text(json.dumps(out, indent=2) + "\n")
