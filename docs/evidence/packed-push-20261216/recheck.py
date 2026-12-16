"""Extend each control above 1% on either clock and the next largest setter."""
from pathlib import Path
import hashlib
import json
import sys
from common import measure
import controls

if not __debug__:
    raise SystemExit("Run without -O")
controls.CASES = ("segments8", "constset16", "cached16", "set256")
if "--capture" in sys.argv:
    original = json.loads(Path("../paired.json").read_text())["sha256"]
    for arm in ("base.time", "new.time"):
        digest = hashlib.sha256(Path(arm).read_bytes()).hexdigest()
        assert digest == original[arm], f"binary changed: {arm}"
    # controls.capture multiplies by six, yielding twelve times the short window.
    measure.CASES = {k: n * 2 for k, n in measure.CASES.items()}
    controls.capture()
controls.report()
