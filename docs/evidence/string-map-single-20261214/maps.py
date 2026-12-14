"""Recheck the field-8 targets and add controls for the single-pair shortcut."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "string-map-output-20261214"))
from maps import TARGETS, collect

collect.BASE = "6381e11cbf7cf61a876e7aace970b5d20b91925b"
collect.CASES.update(dict.fromkeys(
    ["sharereuse2", "borrowreuse2", "sharehighreuse0", "sharehighreuse2"] +
    [f"share{tag}{field}{width}reuse{n}" for tag in ("", "high")
     for field in ("key", "value") for width in ("edge", "over") for n in (1, 2)], 2048))


if __name__ == "__main__":
    if sys.argv[1:] == ["collect", "--profile"]:
        sys.argv.pop(1)
        collect.main()
    else:
        from comparison import show
        if len(sys.argv) != 1 and not (len(sys.argv) == 3 and sys.argv[1] == "--results"):
            sys.exit("usage: maps.py [collect --profile | --results DIR]")
        show(Path(sys.argv[2]) if len(sys.argv) == 3 else HERE, TARGETS)
