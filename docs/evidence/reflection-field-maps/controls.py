"""Recheck the unmodified parser on 20 mixed reads and two reader counts."""
from pathlib import Path
from runpy import run_path

PIN = "2d78c9d5b2e4912a5c9826532becc2359502a00c"
shared = run_path(str(Path(__file__).resolve().parents[1] / "reflection-short-read/results.py"))

if __name__ == "__main__":
    controls = shared["capture"]({"native": (PIN, "native"), "peer": (PIN, "peer")})
    shared["save"]("controls.json.gz", controls)
