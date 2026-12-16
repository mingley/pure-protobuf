"""Recheck the two slow controls with longer batches in all 24 process orders."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import timing

timing.SIZES = {case: 8 * timing.SIZES[case] for case in ("scalar", "blob")}
if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "measure":
        timing.measure(Path(sys.argv[2]))
    else:
        timing.report(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent / "controls")
