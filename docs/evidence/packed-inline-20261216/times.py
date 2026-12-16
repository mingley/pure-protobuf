"""Collect native process timings independently of allocation and instruction builds."""
from pathlib import Path
import sys
import controls
from common import measure

if not __debug__:
    raise SystemExit("Run without -O")

capture = "--capture" in sys.argv
measure.MODES = {"cpu": 16}
if capture:
    measure.capture(Path("paired.csv"), "new")
measure.report(Path("paired.csv") if Path("paired.csv").exists() else Path("paired.csv.gz"))

# The 24-block recheck includes constant ranges, runtime lengths, cold setters and edits.
controls.CASES = ("constset16", "constset256", "set0", "set16", "set256", "rpc8", "parse16", "parse256", "segments8", "append16", "cached16")
if capture:
    controls.capture()
controls.report()
