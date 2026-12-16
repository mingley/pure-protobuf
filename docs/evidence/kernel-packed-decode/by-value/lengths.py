"""Repeat packed controls with varying fixed64 input lengths."""
from pathlib import Path
import sys

sys.path.insert(0, 'docs/evidence/kernel-packed-decode')
import timing

timing.SIZES = {
    "empty": 256, "f3-1": 256, "f3-8": 256, "f3-16": 256, "f3-256": 96,
    "f3-2048": 16, "f2-256": 96, "f6-256": 96, "mixed-256": 16,
    "f2-1": 256, "mixed-1": 96,
}
timing.SEED += 1
if len(sys.argv) == 3 and sys.argv[1] == 'measure':
    timing.measure(Path(sys.argv[2]))
else:
    timing.report(Path(sys.argv[1]))
