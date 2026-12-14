"""Profile warmed Rpc32 size, raw writes and public output on identical-source links."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-field-group-20261214"))
import collect

# Share the counter windows, clocks and sample validation with the field study.
groups = [("sharewide", 5), ("sharelatefull", 9), ("sharelatefullnomap", 9),
          ("full", 16), ("fullnomap", 16)]
modes = ("again", "reuse", "size", "raw")
collect.BASE = "e149ba3d84318c38626c8dc6f9aef7669f4a2a7d"
collect.SHAPES = ("rpc",)
collect.CASES = {f"{prefix}{mode}{n}": 2048 for prefix, n in groups for mode in modes}

if __name__ == "__main__":
    if sys.argv[1:2] == ["collect"]:
        sys.argv.pop(1)
        collect.main()
    else:
        from results import show
        show(HERE, groups, modes)
