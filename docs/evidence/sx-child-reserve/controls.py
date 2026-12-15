"""Repeat every operation where instructions increased by more than 1%."""
from pathlib import Path
import sys

from measure_runs import invoke, m, repeat


def controls(root, collect):
    rows = m.profiles(root)
    repeat.KEYS = [k for k in m.CELLS if rows[k]["trial"][2] > rows[k]["base"][2] * 1.01]
    folder = root / "controls"
    if collect:
        folder.mkdir()
        repeat.invoke = lambda path, *args: invoke(path.parent, *args)
        repeat.run(folder)
    print(len(repeat.KEYS), "controls above the instruction limit")
    repeat.replay(folder)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        controls(Path(sys.argv[2]), True)
    elif len(sys.argv) < 3:
        controls(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent, False)
    else:
        raise SystemExit("controls.py [RESULTS] or controls.py run RESULTS")
