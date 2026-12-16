"""Measure the original reads and remaining Large shifts on a reserved core."""
from pathlib import Path
import sys

from compare_windows import m, repeat

# Repeat the original reads and the controls flagged in the wider trial.
repeat.KEYS = [
    ("nested", "shared-read"), ("large", "shared-read"),
    ("large", "slice-drop"), ("large", "slice-forward"),
    ("large", "shared-edit"), ("large-none", "slice-edit"),
    ("large-sparse", "shared-forward"),
]

if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        root = Path(sys.argv[2]) / "recheck"
        root.mkdir()
        repeat.invoke = lambda path, *args: m.invoke(path.parent, *args)
        repeat.run(root)
    elif len(sys.argv) < 3:
        root = (Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent) / "recheck"
    else:
        raise SystemExit("recheck.py [RESULTS] or recheck.py run RESULTS")
    repeat.replay(root)
