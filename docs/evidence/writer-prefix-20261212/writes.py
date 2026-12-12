"""Time populated prefix cases alongside the existing 20 generated writes."""
import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-sibling-20261212"))
import probe

probe.screen.ROWS.extend(
    f"{shape}:{sink}"
    for shape in ("prefix", "prefix-kept", "prefix-mixed", "prefix-edit")
    for sink in ("reuse", "owned")
)
probe.CASES = ["edit-kept", "prefix-edit"]


def capture(kind):
    if kind == "baseline":
        return probe.measure(["base", "prost"], 6, 1500)
    if kind == "paired":
        return probe.measure(["base", "trial", "prost"], 12, 2400)
    labels = ["base", "trial"]
    versions = json.loads(Path("paired.json").read_text())["versions"]
    data = probe.screen.pairs(labels, 16, 10000)
    data["versions"] = {k: versions[k] for k in labels}
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", choices=("baseline", "paired", "long"))
    args = parser.parse_args()
    if args.capture:
        if args.path.exists():
            parser.error("use a new output path")
        measurements = capture(args.capture)
        with args.path.open("x") as output:
            json.dump(measurements, output, separators=(",", ":"))
            output.write("\n")
    probe.report(json.loads(args.path.read_text()))
