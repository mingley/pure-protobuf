"""Measure short packed prefixes with the same paired protocol as PK-04am."""
import argparse
import os
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-sparse-input-20261214"))
import compare_runs as study

# Keep all 35 original controls. The earlier matrix includes batchwideparse65536.
EXTRA = dict(batchwideread65536=256, batchwidecycle65536=144, batchwideclone65536=384,
             batchwideforward65536=192, batchwideedit65536=192, batchwidesplitread65536=256,
             batchpairparse65536=256, batchpairread65536=256, batchpaircycle65536=144,
             batchwideemptyparse65536=256, batchtripleparse65536=256, batchwidebodyparse65536=1200,
             batchwidebodyread65536=240, batchreversewideparse65536=256,
             batchsharewideparse65536=256, batchsharewideread65536=256,
             batchwideread4096=2400, batchwideread128=12000)
study.CASES = EXTRA | study.CASES
study.READS = tuple(re.sub(r"(\d+)$", r"_\1", k) for k in study.CASES)
study.tails.N = 128


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile", choices=study.tails.BUILDS)
    mode.add_argument("--work", action="store_true")
    mode.add_argument("--variant", choices=("separate", "compact", "guard", "combined", "split", "nested"))
    mode.add_argument("--capture", type=int, metavar="SECOND_CPU")
    mode.add_argument("--results", type=Path)
    args = parser.parse_args()
    if args.profile:
        return study.profile(args.profile)
    if args.work:
        return study.compare()
    if args.variant:
        os.chdir(HERE)
        return study.compare(Path(args.variant))
    first, second = None, args.capture
    if second is None:
        os.chdir(args.results or HERE)
    else:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a second available CPU")
    hashes = study.compare()
    a = study.timings("paired", first, hashes)
    b = study.timings("long", second, hashes)
    if a["cpu"] == b["cpu"]:
        raise ValueError("expected two CPUs")
    print("Throttle events", *(m["cgroup_delta"]["nr_throttled"] for m in (a, b)))
    study.summarize((".",))


if __name__ == "__main__":
    main()
