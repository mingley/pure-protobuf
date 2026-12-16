"""Longer sparse-forwarding checks on two logical CPUs."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-child-windows").resolve()))
from compare_windows import m, repeat

repeat.KEYS = [(c, "slice-forward") for c in ("nested", "nested-none", "nested-sparse", "nested-empty")]
repeat.KEYS.append(("nested", "shared-read"))
schedule = repeat.schedule
repeat.schedule = lambda: ((i, c, s, 50001, t) for i, c, s, _, t in schedule())

if __name__ == "__main__":
    if len(sys.argv) == 3:
        root = Path(sys.argv[1])
        folder = root / sys.argv[2]
        folder.mkdir()
        repeat.invoke = lambda path, *args: m.invoke(root, *args)
        repeat.run(folder)
        repeat.replay(folder)
    else:
        for folder in ("cpu1", "cpu2"):
            print(folder)
            repeat.replay(Path(__file__).parent / folder)
