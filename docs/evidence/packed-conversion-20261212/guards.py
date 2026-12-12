"""Summarize the per-case regressions in the saved small and large controls."""
import json
from pathlib import Path
from statistics import median
import sys


def costs(data, version):
    for case, row in data["versions"][version]["rows"].items():
        start, end = row["costs"]
        yield case, (end["ir"] - start["ir"], row["calls"], row["bytes"])


def report(directory, large):
    for name in ("paired", "long"):
        data = json.loads((directory / f"{name}.json").read_text())
        for col, metric in enumerate(("CPU", "wall")):
            slower = [
                case for case, runs in data["timings"].items()
                if median(a[col] / b[col] for a, b in zip(runs["base"], runs["trial"], strict=True))
                < 1 / 1.02
            ]
            print(name, metric, "losses over 2%", len(slower), "of", len(data["timings"]), *slower)
        if name == "paired":
            base, trial = (dict(costs(data, label)) for label in ("base", "trial"))
            changes = [trial[k][0] / base[k][0] - 1 for k in base]
            print("Small instruction change", f"{min(changes):+.3%} to {max(changes):+.3%}")
            print("Small allocation differences", [k for k in base if trial[k][1:] != base[k][1:]])
    for allocator in ("default", "heap"):
        rows = [row for row in large if row["allocator"] == allocator]
        for metric in ("cpu_us", "wall_us"):
            loss = sum(row[metric]["base_over_trial"] < 1 / 1.02 for row in rows)
            print(allocator, metric, "losses over 2%", loss, "of", len(rows))
        changed = sum(any(row[k]["base"] != row[k]["trial"] for k in ("allocs", "bytes"))
                      for row in rows)
        print(allocator, "allocation differences", changed, "of", len(rows))


if __name__ == "__main__":
    directory = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent
    report(directory, json.load(sys.stdin)["results"])
