"""Independent repeats for the two short first-load cases."""
import json
from pathlib import Path
import resource
from statistics import median
import subprocess
import sys

from loads import command
from report import LABELS


def sample(label, schema):
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    cmd = command("trial" if label == "trial" else "base", "cpu", schema, "cold", 1)
    cpu, wall = map(int, subprocess.check_output(cmd).split(b","))
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    return [cpu, wall, after.ru_minflt - before.ru_minflt]


def check(path, fresh):
    if fresh:
        rows = []
        for i in range(120):
            order = LABELS if i % 6 < 3 else LABELS[::-1]
            k = i % 3
            for name in ("person", "nested"):
                rows.append([name, {a: sample(a, name) for a in order[k:] + order[:k]}])
        with path.open("x") as f:
            json.dump(rows, f, separators=(",", ":"))
            f.write("\n")
    rows = json.loads(path.read_text())
    if len(rows) != 240:
        raise ValueError(path)
    for schema in ("person", "nested"):
        pairs = [r for key, r in rows if key == schema]
        if len(pairs) != 120 or any(set(r) != set(LABELS) for r in pairs):
            raise ValueError(schema)
        for label in LABELS:
            values = [r[label] for r in pairs]
            if any(len(v) != 3 or min(v) <= 0 for v in values):
                raise ValueError(label)
            print(schema, label, "CPU ns, elapsed ns, process minor faults",
                  *map(median, zip(*values)), "paired base/label",
                  *(round(median(r["base"][j] / r[label][j] for r in pairs), 4) for j in (0, 1)))


if __name__ == "__main__":
    check(Path(sys.argv[1]), sys.argv[2:] == ["--capture"])
