"""Screen string map writers on identical deterministic input and two binary layouts."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-field-group-20261214"))
import collect

collect.BASE = "e149ba3d84318c38626c8dc6f9aef7669f4a2a7d"
collect.SHAPES = ("rpc",)
TARGETS = [f"{owner}reuse{n}" for owner in ("share", "borrow") for n in (1, 4, 16)]
CONTROLS = ["widefresh5", "widereuse5", "sharefresh0", "borrowfresh0",
            "sharereuse0", "borrowreuse0"]
OTHER = [f"{owner}{mode}{n}" for owner in ("share", "borrow")
         for mode in ("longreuse", "fresh") for n in (1, 16)]
HIGH = [f"sharehigh{width}reuse{n}" for width in ("", "long") for n in (1, 4, 16)]
collect.CASES = dict.fromkeys(TARGETS + CONTROLS + OTHER + HIGH, 2048)

if __name__ == "__main__":
    if sys.argv[1:] == ["collect", "--profile"]:
        sys.argv.pop(1)
        collect.main()
    else:
        from results import show
        if len(sys.argv) != 1 and not (len(sys.argv) == 3 and sys.argv[1] == "--results"):
            sys.exit("usage: maps.py [collect --profile | --results DIR]")
        show(Path(sys.argv[2]) if len(sys.argv) == 3 else HERE, TARGETS)
