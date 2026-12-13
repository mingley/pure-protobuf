"""Probe the cost of doubling the number of IDs while the tail stays fixed."""
from hashlib import sha256
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-construction-20261211"))
import measure

BUILDS = ("base", "trial/trial", "outlined/trial")
SIZES = (32, 64, 128, 256, 512)


def capture():
    hashes = [sha256(Path(b + ".time").read_bytes()).hexdigest() for b in BUILDS]
    counts = {}
    for shape in ("negative", "nine"):
        for size in SIZES:
            case = f"read{shape}{size}"
            counts[case] = []
            for binary in BUILDS:
                first, second = (measure.sample(binary, "pbrs", case, "ir", i) for i in range(2))
                counts[case].append((second[-1] - first[-1]) / (second[0] - first[0]))
    with open("loop_cost.json", "x") as f:
        json.dump({"sha256": hashes, "instructions": counts}, f, indent=2)
        f.write("\n")


def report():
    data = json.loads((HERE / "loop_cost.json").read_text())
    hashes = data["sha256"]
    for i, folder in enumerate(("trial", "outlined"), 1):
        batch = json.loads((HERE / folder / "paired.json").read_text())["sha256"]
        if [batch["base.time"], batch["trial.time"]] != [hashes[0], hashes[i]]:
            raise ValueError(f"unexpected {folder} binaries")
    print("case              current    inline    helper   inline delta   helper delta")
    for shape in ("negative", "nine"):
        for size in SIZES:
            key = f"read{shape}{size}"
            a, b, c = data["instructions"][key]
            print(f"{key:16} {a:8.0f} {b:9.0f} {c:9.0f} {b - a:14.0f} {c - a:14.0f}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        capture()
    elif len(sys.argv) == 1:
        report()
    else:
        sys.exit("usage: loop_cost.py [--capture]")
