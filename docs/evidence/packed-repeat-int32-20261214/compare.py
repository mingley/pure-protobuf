"""Check the fresh baseline against PK-04ba and replay its timing losses."""
import gzip
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PRIOR = HERE.parent / "packed-borrow-int32-20261214"
sys.path.insert(0, str(PRIOR))
import borrow
import report


def check_base():
    count = 0
    for group in ("", "original", "controls", "private"):
        saved = report.load(PRIOR / group / "new/work.json.gz")
        with gzip.open(HERE / group / "old/work.json.gz") as f:
            fresh = json.load(f, object_pairs_hook=report.unique)
        if fresh["base"] != "e149ba3d84318c38626c8dc6f9aef7669f4a2a7d":
            raise ValueError("wrong baseline")
        if saved["layout"] != fresh["layout"] or saved["rows"] != fresh["rows"]:
            raise ValueError(f"changed work in {group}")
        count += sum("/pbrs/" in key for key in saved["rows"])
    print(count, "cases matched the prior work and allocation counts")


def timing():
    hashes, _ = report.work(PRIOR)
    pairs = report.read_times(PRIOR, hashes)
    repeats = [report.load(PRIOR / name) for name in ("recheck.json.gz", "additional.json.gz")]
    if repeats[0]["sha256"] != repeats[1]["sha256"]:
        raise ValueError("repeat executables changed")
    for name in ("old", "new"):
        if hashes[name]["field.time"] != repeats[0]["sha256"][name]:
            raise ValueError("unexpected timing executable")
    runs = [run for group in repeats for run in group["runs"]]
    if len({r["cpu"] for r in runs}) != 4:
        raise ValueError("expected four different CPUs")
    print("Prior base / current writer on CPU and elapsed clocks")
    for case in borrow.suite.cases:
        key = f"/{case}/pbrs/rpc"
        ratios = [report.ratio(r["rows"], "old" + link + key, "new" + link + key, clock)
                  for data, links in ((pairs, ("",)), (runs, ("", "2")))
                  for r in data for link in links for clock in (1, 2)]
        if max(ratios) < 1:
            print(case, len(ratios), f"ratios below one, {min(ratios):.4f}–{max(ratios):.4f}")


if __name__ == "__main__":
    check_base()
    timing()
