"""Paired CPU samples and a longer control check for generated ID lists."""
from pathlib import Path
import sys

# Also consumed by docs/benchmarks/targets.py.
CASES = {
    "constset16": 300000, "set16": 200000, "first16": 100000,
    "cached16": 250000, "parse16": 150000, "parse256": 50000,
    "read16": 100000, "segments8": 60000, "append16": 50000,
    "first8": 100000, "first9": 100000, "first15": 100000,
    "first17": 90000, "first256": 12000,
}


if __name__ == "__main__":
    import controls
    from common import measure

    if not __debug__:
        raise SystemExit("Run without -O")
    capture = "--capture" in sys.argv
    measure.MODES = {"cpu": 16}
    measure.CASES = CASES.copy()
    if capture:
        measure.capture(Path("paired.csv"), "new")
    measure.report(Path("paired.csv") if Path("paired.csv").exists() else Path("paired.csv.gz"))
    controls.CASES = (
        "first9", "first16", "first8", "first17", "first256",
        "constset16", "parse16", "parse256", "cached16",
    )
    if capture:
        controls.capture()
    controls.report()
