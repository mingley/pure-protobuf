"""Check the held generator variant. Run from the repository root."""
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-child-windows").resolve()))
from compare_windows import m, repeat

root = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent
data = m.profiles(root)
for key in m.LIVE:
    assert data[key]["base"] == data[key]["trial"], key
for key in m.CELLS:
    a, b = (data[key][role] for role in ("base", "trial"))
    assert a[:2] == b[:2] and a[2] >= b[2], key
    if key in (("large", "shared-read"), ("large", "slice-drop")):
        print(*key, "instructions", a[2], b[2])
for role in ("base", "trial"):
    rows = [json.loads(s) for s in (root / f"{role}-windows.jsonl").read_text().splitlines()]
    assert [row[0] for row in rows] == ["nested", "nested-none", "large", "large-none"]
    assert rows[2][-1] == (464000 if role == "base" else 0)

repeat.KEYS = [("large", "shared-read"), ("large", "slice-drop"), ("large", "slice-forward"),
               ("large-none", "slice-edit"), ("large-sparse", "shared-forward")]
schedule = repeat.schedule
repeat.schedule = lambda: ((i, c, s, 251, t) for i, c, s, n, t in schedule())
for name in ("screen", "idle"):
    folder = root / name
    if len(sys.argv) == 2:
        folder.mkdir()
        repeat.invoke = lambda path, *args: m.invoke(root, *args)
        repeat.run(folder)
    print(name)
    repeat.replay(folder)
