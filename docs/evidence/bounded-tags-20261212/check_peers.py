"""Check the five-byte rule against the PK-04i snapshot and fresh peer runs."""
import csv
import io
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
HISTORY = HERE.parent / "nonminimal-tags-20261212"
sys.path.insert(0, str(HISTORY))
from compare import capture


def rows(tsv):
    return list(csv.DictReader(io.StringIO(tsv), delimiter="\t"))


def check(previous, current):
    if len(previous) != 33 or len(current) != len(previous):
        raise ValueError("expected the 33 PK-04i inputs")
    changed = set()
    for old, new in zip(previous, current, strict=True):
        for key in ("case", "hex", "cpp", "upb", "prost"):
            if old[key] != new[key]:
                raise ValueError((key, old, new))
        for path in ("plain", "typed", "dynamic", "pooled"):
            if new[path] != new["cpp"]:
                raise ValueError(("C++ mismatch", path, new))
            if old[path] != new[path]:
                if old[path] != "err" or new["upb"] == "err":
                    raise ValueError(("unexpected change", path, old, new))
                changed.add((path, new["case"]))
    if len(changed) != 44 or len({case for _, case in changed}) != 11:
        raise ValueError(("expected eleven newly accepted inputs on each pbrs path", changed))


if __name__ == "__main__":
    reference = (HISTORY / "results.tsv").read_text()
    observed = capture(Path(sys.argv[1]).resolve())
    check(rows(reference), rows(observed))
    print("All 33 outputs match C++ on all four Rust paths. Exactly 11 inputs changed.")
