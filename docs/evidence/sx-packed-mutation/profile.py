"""Run the standard SX counter with isolated per-operation inputs."""
from pathlib import Path
import sys

sys.path.insert(0, "docs/evidence/sx-packed-copy")
import sx_cost

sx_cost.cases = [("large", f"{src}-stage-{op}") for src in ("slice", "shared")
                 for op in ("clone", "append", "write", "drop")]
if len(sys.argv) == 3:
    sx_cost.profile(sys.argv[2])
else:
    sx_cost.inspect()
