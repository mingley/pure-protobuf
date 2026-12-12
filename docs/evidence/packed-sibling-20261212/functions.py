"""Count instructions in the generated methods themselves, excluding callees."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

CASES = ("edit", "edit-kept", "edit-mixed")
METHODS = ("compute_size", "write_to")


def read(path):
    totals = {name: 0 for name in METHODS}
    method, edge = None, False
    for line in path.read_text().splitlines():
        if line.startswith("fn="):
            method = next((m for m in METHODS if f"::TestAllTypesProto3>::{m}" in line), None)
        elif line.startswith("calls="):
            edge = True
        elif line[:1].isdigit():
            if method and not edge:
                totals[method] += int(line.split()[1])
            edge = False
    return totals


def capture():
    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "cost"
        totals = {}
        for name in CASES:
            totals[name] = []
            for batches in (8, 16):
                subprocess.run(["valgrind", "--quiet", "--tool=callgrind", "--compress-pos=no",
                                "--compress-strings=no", f"--callgrind-out-file={log}",
                                "./base.cpu", "small", "pbrs", name, "reuse", str(batches)],
                               check=True, stdout=subprocess.DEVNULL)
                totals[name].append(read(log))
        return totals


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    if args.run:
        with args.file.open("x") as f:
            json.dump(capture(), f, indent=2)
            f.write("\n")
    result = json.loads(args.file.read_text())
    print("case", *METHODS)
    for case in CASES:
        a, b = result[case]
        values = [(b[m] - a[m]) / 512 for m in METHODS]
        if min(values) <= 0:
            raise ValueError(case)
        print(case, *values)
