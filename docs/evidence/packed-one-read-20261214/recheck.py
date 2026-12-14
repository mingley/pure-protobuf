"""Repeat flagged reads in longer alternating pairs of both pbrs builds."""
import argparse
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-sparse-input-20261214"))
import controls
from compare import HERE, study

controls.SELECTED = (
    "read1", "shareread1", "read4", "read16", "read256", "cached1", "cached16",
    "cached256", "cycle1", "readsend1", "readedit1", "fullforward16", "batchclone65536",
    "batchread128", "batchcycle65536"
)
controls.measure.CASES = {k: study.CASES[k] * 6 for k in controls.SELECTED}

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--results", type=Path, default=HERE / "first")
    args = parser.parse_args()
    root = Path(".") if args.capture else args.results
    refs = [study.load(root / (run + ".json")) for run in ("paired", "long")]
    path = root / "controls.json.gz"
    if args.capture:
        controls.capture(path, [ref["cpu"] for ref in refs])
    controls.report(path, refs)
