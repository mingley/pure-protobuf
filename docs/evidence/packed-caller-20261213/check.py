"""Measure loop overhead first, then replay the full generated binding comparison."""
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-tail-20261213"))
import loop_cost
from compare_tail import report


def read_loop(folder):
    data = json.loads((folder / "loop_cost.json").read_text())
    before = json.loads((loop_cost.HERE / "loop_cost.json").read_text())
    print("case              current   prior helper   caller   caller delta")
    for shape in ("negative", "nine"):
        for n in loop_cost.SIZES:
            key = f"read{shape}{n}"
            base, trial = data["instructions"][key]
            prior, _, helper = before["instructions"][key]
            if prior != base:
                print(f"{key} previous baseline differs by {prior - base:g} instructions")
            print(f"{key:16} {base:8.0f} {helper:14.0f} {trial:8.0f} {trial-base:14.0f}")
    return data["sha256"]


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture-loop"]:
        loop_cost.BUILDS = ("base", "trial/trial")
        loop_cost.capture()
        read_loop(Path.cwd())
    elif len(sys.argv) == 1:
        hashes = read_loop(HERE)
        paired = json.loads((HERE / "paired.json").read_text())["sha256"]
        if hashes != [paired["base.time"], paired["trial.time"]]:
            raise ValueError("loop counts must use the timed binaries")
        sys.argv.extend(["--results", str(HERE)])
        report.main()
    else:
        report.main()
