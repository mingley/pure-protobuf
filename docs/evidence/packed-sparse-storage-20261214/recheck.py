"""Recheck the unread clone timing flag and the other one-ID controls."""
import argparse
import json
import os
from pathlib import Path
from sparse import HERE, shared

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--capture", action="store_true")
args = parser.parse_args()
if not args.capture:
    os.chdir(HERE)
measure = shared.measure
measure.CASES = {k: n * 8 for k, n in shared.CASES.items() if k.endswith("1")}
measure.PEERS = ("pbrs",)
measure.MODES = {"cpu": 32}
for name in ("paired", "long"):
    ref = json.loads(Path(name + ".json").read_text())
    cpu = ref["cpu"]
    stem = Path("recheck" + str(cpu))
    path = stem.with_suffix(".csv")
    if args.capture:
        os.sched_setaffinity(0, {cpu})
        measure.capture(path, "trial")
    elif not path.exists():
        path = stem.with_suffix(".csv.gz")
    meta = json.loads(stem.with_suffix(".json").read_text())
    if meta["cpu"] != cpu or meta["sha256"] != ref["sha256"]:
        raise ValueError("recheck needs the same binaries on the same CPU")
    print("CPU", cpu, "throttle events", meta["cgroup_delta"]["nr_throttled"])
    measure.report(path)
