"""Compare a scratch decoder to the shipping build, retaining both linked Prost controls."""
import argparse
from pathlib import Path
import sys

from reads import CASES, HERE, measure

sys.path.insert(0, str(HERE.parent / "packed-wide-reads-20261211"))
from measure_reads import compare_peers
sys.path.insert(0, str(HERE.parent / "packed-validate-20261212"))
from score import timings

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("file", type=Path)
parser.add_argument("--capture", action="store_true")
parser.add_argument("--suite", choices=["groups", "controls", "segments"], default="groups")
parser.add_argument("--repeat", action="store_true")
args = parser.parse_args()
name = "long" if args.repeat else "paired"
if args.file.name not in (f"{name}.csv", f"{name}.csv.gz"):
    parser.error(f"expected {name}.csv or {name}.csv.gz")
if args.file.suffix == ".gz" and args.file.with_suffix("").exists():
    parser.error("remove the ambiguity between compressed and uncompressed samples")
counts = {
    "groups": dict.fromkeys(CASES, 6000),
    "controls": {"readpairs256": 20000, "readones256": 25000, "cachedlarge256": 160000,
                 "readnegative256": 4000, "readmixed256": 10000},
    "segments": {"readsplit16": 20000, "readsplit256": 4000, "readeight256": 4000,
                 "readmixed256": 4000, "appendsplit256": 4000},
}[args.suite]
measure.CASES = {case: n * (4 if args.repeat else 1) for case, n in counts.items()}
if args.repeat:
    measure.MODES = {"cpu": 16}
if args.capture:
    if args.file.suffix != ".csv" or args.file.with_suffix(".json").exists():
        parser.error("capture requires a new CSV and new metadata file")
    measure.capture(args.file, "trial")
measure.report(args.file)
compare_peers(args.file)

timings(args.file.parent, name, len(counts))
