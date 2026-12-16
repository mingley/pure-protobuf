"""Replay from the repository root or pass a profile directory to collect pairs."""
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-child-windows").resolve()))
from compare_windows import m, repeat


def check(root, collect):
    profiles = m.profiles(root)
    for key in m.LIVE:
        assert profiles[key]["base"] == profiles[key]["trial"], key
    for key in m.CELLS:
        base, trial = (profiles[key][r] for r in ("base", "trial"))
        assert base[:2] == trial[:2] and trial[2] <= base[2] * 1.01, key
        if key == ("nested", "shared-read"):
            assert trial[2] <= base[2] * .98, key
    for role in ("base", "trial"):
        windows = [json.loads(line) for line in (root / f"{role}-windows.jsonl").read_text().splitlines()]
        assert [row[0] for row in windows] == ["nested", "nested-none", "large", "large-none"]
        assert windows[0][3] == (4640 if role == "base" else 0)
        assert windows[2][-1] == 464000
    m.replay(root)

    # Rerun complete reads, forwarding and every consistent timing loss.
    keys = [(c, op) for c in ("nested", "large") for op in
            ("shared-read", "slice-drop", "slice-forward", "shared-edit")]
    keys.append(("nested-sparse", "slice-forward"))
    for key, pairs in m.timings(root).items():
        if key not in keys and any(sum(row["trial"][i] > row["base"][i] for row in pairs) >= n
                                   for i, n in enumerate((6, 6, 5))):
            keys.append(key)
    repeat.KEYS = keys
    original = repeat.schedule
    repeat.schedule = lambda: ((i, c, s, 251 if c.startswith("large") else n, t)
                               for i, c, s, n, t in original())
    repeat.invoke = lambda path, *args: m.invoke(root, *args)
    for run in ("first", "second"):
        folder = root / run
        if collect:
            folder.mkdir()
            repeat.run(folder)
        print(run)
        repeat.replay(folder)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Enable Python assertions")
    if len(sys.argv) == 1:
        check(Path(__file__).parent, False)
    elif len(sys.argv) == 2:
        check(Path(sys.argv[1]), True)
    else:
        raise SystemExit("check.py [PROFILE_DIRECTORY]")
