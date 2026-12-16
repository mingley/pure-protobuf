"""Recheck every consistent timing loss, plus an identical-binary control."""
from pathlib import Path
import sys

from compare_windows import m, repeat


def controls(root, collect):
    def suspect(pairs):
        return any(sum(r["trial"][i] > r["base"][i] for r in pairs) >= limit
                   for i, limit in enumerate((6, 6, 5)))

    repeat.KEYS = [k for k, v in m.timings(root).items()
                   if k not in repeat.KEYS and suspect(v)]
    folder = root / "controls"
    if collect:
        folder.mkdir()
        repeat.invoke = lambda path, *args: m.invoke(path.parent, *args)
        repeat.run(folder)
    print(len(repeat.KEYS), "additional timing recheck(s)")
    repeat.replay(folder)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        controls(Path(sys.argv[2]), True)
    elif len(sys.argv) < 3:
        controls(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent, False)
    else:
        raise SystemExit("controls.py [RESULTS] or controls.py run RESULTS")
