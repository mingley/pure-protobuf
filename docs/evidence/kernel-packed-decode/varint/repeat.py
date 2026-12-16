"""Repeat the varint comparison with the short and long pair."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

PROBES = ("varint", "small-long-pair")
timing.SIZES = {k: timing.SIZES[k] for k in PROBES}
if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "measure":
        timing.measure(Path(sys.argv[2]))
    else:
        timing.report(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent / "extra")
