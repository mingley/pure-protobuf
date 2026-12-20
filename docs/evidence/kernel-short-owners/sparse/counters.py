"""Check allocation invariants across the main and boundary matrices."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from report import METRICS, rows


def counters(root, inputs):
    data = {}
    for row in rows(root, "heap"):
        key = tuple(row[k] for k in ("allocator", "case", "mode", "role", "stage"))
        assert key not in data
        data[key] = tuple(int(row[k]) for k in METRICS)
    assert len(data) == inputs * 2 * 4 * 8
    for (kind, case, mode, role, stage), values in data.items():
        if role == "repeat":
            assert values == data[kind, case, mode, "base", stage]
        other = data["jemalloc", case, mode, role, stage]
        for i in (0, 1, 2, 4):  # calls, requested, live and peak requested bytes
            assert values[i] == other[i]
        if stage == "drop":
            expected = (0, 0) if role == "upb" else (288, 296 if kind == "glibc" else 320)
            assert values[2:4] == expected
    return data


def main(root):
    primary = counters(root, 51)
    controls = counters(root / "controls", 15)
    for (kind, case, mode, role, stage), values in controls.items():
        if mode == "one":
            assert values == primary[kind, case, "first", role, stage]
    print(f"Verified {len(primary)} main and {len(controls)} boundary records")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
