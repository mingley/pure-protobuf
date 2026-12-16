"""Recheck the 16-word and 256-word move controls with the full A/A/B schedule."""
import sys
import controls
from compare import fixed

if not __debug__:
    raise SystemExit("Run without -O")


def moved(case, arm, block):
    return fixed("base" if arm == "same" else arm, "move", int(case[4:]), 7000)


controls.CASES = ("move16", "move256")
controls.check = moved
if "--capture" in sys.argv:
    controls.capture()
controls.report()
