"""Reuse the borrowed-input study's generated Rust and Prost operations."""
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PREVIOUS = HERE.parent / "packed-borrow-int32-20261214"
sys.path.insert(0, str(PREVIOUS))
import borrow

suite = borrow.suite
suite.collect.BASE = "e149ba3d84318c38626c8dc6f9aef7669f4a2a7d"
if sys.argv[1:2] == ["private"]:
    del sys.argv[1]
    import private
suite.HERE = HERE / suite.HERE.relative_to(PREVIOUS)

if __name__ == "__main__":
    if sys.argv[1:2] != ["collect"]:
        raise SystemExit("Use profile.sh to collect baseline work, or reuse.py for results")
    suite.main()
