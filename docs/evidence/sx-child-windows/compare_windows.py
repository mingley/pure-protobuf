"""Measure generated parent-to-child merges on shared and borrowed input."""
from itertools import product
import json
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-child-storage").resolve()))
import compare
from compare import m, repeat

cases = ("nested", "nested-none", "nested-empty", "nested-sparse",
         "large", "large-none", "large-sparse", "large-bare")
ops = ("drop", "read", "forward", "edit")
m.LIVE = list(product(cases, m.SOURCES))
m.CELLS = [(case, f"{source}-{op}") for case, source in m.LIVE for op in ops]
repeat.KEYS = [(c, f"{s}-{op}") for c in ("nested", "large")
               for s in m.SOURCES for op in ("drop", "read")]
repeat.KEYS += [(c, "shared-read") for c in ("nested-none", "large-none", "nested-sparse", "large-sparse")]


def profile(root, role):
    m.profile(root, role)
    if role == "prost":
        return
    sys.path.insert(0, str(root / "tools"))
    from flame import draw, frames_for
    rows = [json.loads(row) for row in (root / f"{role}.jsonl").read_text().splitlines()]
    with (root / f"{role}-windows.jsonl").open("x") as out:
        for c in ("nested", "nested-none", "large", "large-none"):
            path = root / f"{c}-{role}.cg"
            m.invoke(root, role, "time", c, "shared-read", 8, "valgrind",
                     "--tool=callgrind", "--quiet", "--collect-atstart=no",
                     "--toggle-collect=*record_window", "--compress-pos=no",
                     "--compress-strings=no", "--separate-callers=32",
                     f"--callgrind-out-file={path}")
            total = int(re.search(r"^summary: (\d+)$", path.read_text(), re.M)[1])
            frames = frames_for(path)
            assert frames[("sx_large_decode::record_window",)] == total
            assert total == next(r[-1] for r in rows if r[:2] == [c, "shared-read"])
            counts = [sum(v for k, v in frames.items() if len(k) >= 2 and
                          k[-1] == "<pbrs::lazy::Wire>::window" and
                          f"::{parent}>::merge_inner" in k[-2])
                      for parent in ("Nested", "Branch", "Large", "Record")]
            print(json.dumps([c, 8, total, *counts]), file=out)
            if c in ("nested", "large"):
                draw(path)


if __name__ == "__main__":
    if sys.argv[1:] in ([], ["replay"]):
        root = Path(__file__).parent
        m.replay(root)
        repeat.replay(root)
    else:
        compare.capture = profile
        compare.main()
