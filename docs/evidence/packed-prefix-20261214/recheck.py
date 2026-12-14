"""Repeat the longer PK-04am control pairs for short prefixes."""
import argparse
import json
from pathlib import Path

from prefix import HERE, study
import controls

MAIN = (
    "batchwideparse65536", "batchwideread65536", "batchwidecycle65536",
    "batchpairread65536", "batchparse65536", "batchread65536", "batchclone65536",
    "batchwideread128", "batchwidebodyread65536", "batchwideforward65536",
    "batchwideedit65536", "batchsharewideread65536", "batchreversewideparse65536",
    "batchemptyparse65536", "read1", "read4", "read16", "read256", "shareread1",
    "fullforward16", "fulledit16", "fullsharecycle16", "fullsend1",
    "mixed16", "sharemixed16", "split256", "sharesplit256",
)
WRITES = ("batchedit65536", "batchforward65536", "batchwideedit65536",
          "fullforward16", "fullsend1", "fullsharecycle16")

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--writes", action="store_true", help="repeat the extra write controls")
    args = parser.parse_args()
    controls.SELECTED = WRITES if args.writes else MAIN
    controls.measure.CASES = {case: study.CASES[case] * 6 for case in controls.SELECTED}
    root = Path(".") if args.capture else HERE
    refs = [json.loads((root / (name + ".json")).read_text()) for name in ("paired", "long")]
    path = root / ("writes.json.gz" if args.writes else "controls.json.gz")
    if args.capture:
        controls.capture(path, [ref["cpu"] for ref in refs])
    controls.report(path, refs)
