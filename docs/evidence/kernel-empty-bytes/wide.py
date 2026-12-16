from pathlib import Path
import sys
sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing
timing.SIZES = {k: 384 for k in ("f4-256", "f5-256", "f16-256", "f2048-256")}
if len(sys.argv) > 2:
    timing.measure(Path(sys.argv[2]))
else:
    timing.report(Path(sys.argv[1]))
