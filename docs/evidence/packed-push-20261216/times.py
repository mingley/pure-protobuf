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

# The 24-block A/A/B recheck includes fresh push, nearby edits and reads.
controls.CASES = ("push1","append16","constset16","set0","parse16","parse256","cached16","read16","segments8")
if capture:
    controls.capture()
controls.report()
