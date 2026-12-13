"""Check full generated reads with identical inputs, policies and linked Prost controls."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-getter-20261213"))
import report

if __name__ == "__main__":
    # Keep all ownership, frame size and segmentation cases. The instrumented
    # getter explicitly runs 16 IDs for each separate latency distribution.
    report.FULL = {k: n for k, n in report.FULL.items() if k.startswith(("share", "slice", "frame"))}
    report.EDITS = {"appendblend16": 16000}
    report.shared.CASES = report.FULL | report.EDITS | report.CONTROLS
    report.shared.READS = tuple(mode + layout for mode in ("share", "slice")
                                for layout in ("single", "split", "eight"))
    if len(sys.argv) == 1:
        sys.argv.extend(["--results", str(HERE / "generated")])
    report.main()
