"""Repeat key parse controls at six times the normal batch length."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

timing.SIZES = {k: 6 * timing.SIZES[k] for k in ("negative-first", "mixed-256", "empty")}
if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "measure":
        timing.measure(Path(sys.argv[2]))
    else:
        timing.report(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent / "long")
