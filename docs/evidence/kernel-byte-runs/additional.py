"""4x batch recheck for candidate controls below 0.985 in the full run or repeat."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

timing.SIZES = {k: 4 * timing.SIZES[k] for k in ("f2-256", "f6-256", "mixed-1", "blob", "f6-1")}
if __name__ == '__main__':
    if sys.argv[1] == "measure":
        timing.measure(Path(sys.argv[2]))
    else:
        timing.report(Path(sys.argv[1]))
