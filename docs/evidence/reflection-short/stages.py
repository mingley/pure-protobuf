"""Partition self instructions. Never sum a call's inclusive cost twice."""
from collections import Counter
import json
from pathlib import Path


def partition(path, detached):
    tally = Counter()
    skip_edge = False
    for line in path.read_text().splitlines():
        if line.startswith("summary: "):
            total = int(line.split()[1])
        elif line.startswith("fn="):
            if "::compute_size" in line:
                group = "preflight"
            elif "::packed_payload" in line and "::call_once" in line:
                group = "emit"
            elif detached and "::packed_payload" in line:
                group = "prefix"
            else:
                group = "other"
        elif line.startswith("calls="):
            skip_edge = True
        elif line[:1].isdigit():
            if not skip_edge:
                tally[group] += int(line.split()[1])
            skip_edge = False
    assert sum(tally.values()) == total
    assert tally["preflight"] and tally["emit"]
    assert bool(tally["prefix"]) == detached
    return tally


def collect():
    result = {}
    for name in ("old", "grouped", "current", "size", "emit", "old-out", "grouped-out"):
        source = name.removesuffix("-out")
        rows = json.loads(Path(source + ".json").read_text())
        detached = name != source
        stages = {}
        for i, (key, costs) in enumerate(rows.items(), 1):
            if key.endswith("/reuse") and key.split("/")[0].startswith(("several", "words", "double", "control")):
                row = partition(Path(f"{name}.cg.{2*i}"), detached)
                if not detached:
                    assert sum(row.values()) == costs[1]
                stages[key] = row
        result[name] = stages
        print(name, dict(stages["several/reuse"]))
    Path("stages.json").write_text(json.dumps(result) + "\n")


if __name__ == "__main__":
    collect()
