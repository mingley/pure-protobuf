"""Replay UK-07p profiles and balanced Rust/C measurements from the repository root."""
import argparse
import json
from pathlib import Path

import widths
from cases import WIDTHS, fixtures
import timing


def compare(folder, inputs, scored):
    def load(arm):
        rows = [json.loads(line) for line in (folder / f"{arm}.jsonl").read_text().splitlines()]
        index = {r["case"]: r for r in rows}
        assert len(index) == len(rows) and index.keys() == inputs
        assert {k for k, r in index.items() if "instructions" in r} == scored.keys()
        return index

    before, after = map(load, ("base", "fast"))
    for name, a in before.items():
        b = after[name]
        assert a["op"] == b["op"] == "read"
        for key in ("requests", "bytes", "frees"):
            assert 0 < b[key] <= a[key], (name, key)
        if name in scored:
            target = name in ("negative-first", "narrow-16", "narrow-64", "narrow-256",
                              "wide-16-0", "wide-256-0")
            assert 0 < b["instructions"] <= a["instructions"] * (.98 if target else 1.01), name
            if target:
                assert b["requests"] < a["requests"] and b["bytes"] < a["bytes"], name
                print(name, "requests", a["requests"], b["requests"], "instructions",
                      a["instructions"], b["instructions"])


def check(root, profiles_only):
    compare(root, dict(fixtures()).keys(), timing.SIZES)
    compare(root / "widths", widths.sizes(timing.SIZES).keys(), widths.sizes(timing.SIZES))
    assert json.loads((root / "edge.json").read_text()) == {
        "canonical": 88, "normalized": 71, "rust_rejected": 13}
    split = set()
    for line in (root / "split.txt").read_text().splitlines():
        field, n, m, *values = map(int, line.split())
        assert len(values) == 6 and values[:3] == values[3:] and min(values) > 0
        assert (field, n, m) not in split
        split.add((field, n, m))
    assert split == {(field, n, m) for field in WIDTHS for n in (3, 5, 7, 11, 15, 31, 63, 127, 255)
                     for m in (1, 4, n)}
    print("72 canonical, 189 split and 172 int64 checks")
    if not profiles_only:
        timing.report(root)
        timing.SIZES = widths.sizes(timing.SIZES)
        timing.report(root / "widths")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Enable Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=Path(__file__).parent)
    parser.add_argument("--profiles", action="store_true")
    args = parser.parse_args()
    check(args.root, args.profiles)
