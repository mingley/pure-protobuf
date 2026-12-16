"""Repeat both dynamic small setters alongside the 16-ID and unrelated controls."""
import sys
import controls

if not __debug__:
    raise SystemExit("Run without -O")
controls.CASES = ("set0",) if "--empty" in sys.argv else ("set1", "set16", *controls.CASES)
if "--capture" in sys.argv:
    controls.capture()
controls.report()
