"""Single-core AB/BA warm timing. Run separately from builds and instruction counts."""
from pathlib import Path
import os
import sys
import subprocess
import json
from instructions import PROFILE

def main(root,role,runs):
    assert len(os.sched_getaffinity(0)) == 1
    for i in range(runs):
        for j, name in enumerate(PROFILE):
            for op in ("write","size"):
                order = ("base", role)
                if (i+j)%2:
                    order=order[::-1]
                n = 4096 if name == "mixed-256" and op == "write" else 16384
                for idx,variant in enumerate(order):
                    cpu, p50, p99 = map(int, subprocess.check_output([
                        root/variant/"time", root/"data"/name, op, str(n)], text=True).split())
                    print(json.dumps({"run":i,"case":name,"op":op,"role":variant,"idx":idx,
                                      "n":n,"cpu_ns":cpu/n,"p50_ns":p50,"p99_ns":p99}),flush=True)

if __name__ == "__main__":
    main(Path(sys.argv[1]),sys.argv[2],int(sys.argv[3]))
