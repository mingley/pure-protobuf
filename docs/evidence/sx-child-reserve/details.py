"""Separate reservation work, child allocation and shared-input overhead."""
from itertools import product
import json
from pathlib import Path
import re
import sys

import measure_runs as d

CASES = ("nested", "nested-empty", "list10", "fit7", "fit8")
ROWS = list(product(CASES, ("base", "trial"), (8, 128)))
SHARED = ("nested", "nested-none", "large", "large-none")


def capture(root, case, role, n, op):
    path = root / f"{case}-{role}-{op}-{n}.cg"
    d.invoke(root, role, "time", case, op, n, "valgrind",
             "--tool=callgrind", "--quiet", "--collect-atstart=no",
             "--toggle-collect=*record_window", "--compress-pos=no",
             "--compress-strings=no", "--separate-callers=32",
             f"--callgrind-out-file={path}")
    total = int(re.search(r"^summary: (\d+)$", path.read_text(), re.M)[1])
    frames = frames_for(path)
    assert frames[("sx_large_decode::record_window",)] == total

    def cost(name):
        return sum(v for k, v in frames.items() if name in k[-1] and
                   not any(name in s for s in k[:-1]))

    def caller(parent, child):
        return sum(v for k, v in frames.items() if len(k) >= 2 and
                   parent in k[-2] and k[-1] == child)

    if op == "shared-read":
        parts = [caller(f"::{t}>::merge_inner", "<pbrs::lazy::Wire>::window")
                 for t in ("Branch", "Record", "Nested", "Large")]
    else:
        parts = [cost("::grow_one"), cost("::reserve::do_reserve"),
                 cost("::Branch>::merge_inner"), cost("::Nested>::merge_inner"),
                 caller("::Branch>::merge_inner", "malloc")]
    return [case, role, n, total, *parts]


def replay(root):
    profiles = d.m.profiles(root)
    for file, keys, width, op in [
        ("detail.jsonl", ROWS, 6, "slice-drop"),
        ("windows.jsonl", [(c, "base", 8) for c in SHARED], 5, "shared-read"),
    ]:
        for line, key in zip((root / file).read_text().splitlines(), keys, strict=True):
            case, role, n, *v = json.loads(line)
            if (case, role, n) != key or max(d.m.numbers(v, width)) != v[0] or not v[0]:
                raise ValueError(line)
            if n == 8 and case in d.CASES and v[0] != profiles[case, op][role][2] * n:
                raise ValueError(line)
            print(case, role, n, *(round(x / n, 2) for x in v))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "collect":
        root = Path(sys.argv[2])
        sys.path.insert(0, str(root / "tools"))
        from flame import frames_for
        with (root / "detail.jsonl").open("x") as out:
            for c, r, n in ROWS:
                print(json.dumps(capture(root, c, r, n, "slice-drop")), file=out)
        with (root / "windows.jsonl").open("x") as out:
            for c in SHARED:
                print(json.dumps(capture(root, c, "base", 8, "shared-read")), file=out)
        replay(root)
    else:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent)
