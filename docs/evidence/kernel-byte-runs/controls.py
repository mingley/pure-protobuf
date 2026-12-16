"""Repeat controls flagged in the inline screen, plus empty and signed controls."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/kernel-packed-decode")
import timing

CONTROLS = {"ordinary": ("f3-256", "mixed-256", "f16-8", "long-pair", "negative-first", "empty"),
            "bytes": ("empty",)}

if __name__ == "__main__":
    _, schema, *args = sys.argv
    if schema == "bytes":
        sys.path.insert(0, "docs/evidence/kernel-byte-headers")
        import bytes_timing  # sets the existing timing module's batch sizes
    timing.SIZES = {name: timing.SIZES[name] * 4 for name in CONTROLS[schema]}
    if len(args) == 2 and args[0] == "measure":
        timing.measure(Path(args[1]))
    else:
        timing.report(Path(args[0]))
