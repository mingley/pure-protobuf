"""Run complete allocation histories with independent processes in balanced order."""
import csv
import gzip
import json
import os
import random
import subprocess
import sys
from pathlib import Path

ARMS = ("base", "repeat", "compact", "upb")
FIELDS = "allocator case mode block position role real_first rounds calls real_ns floor_ns".split()


def schedule(path):
    rows = {}
    with gzip.open(path / "events.jsonl.gz") as f:
        for line in f:
            name, mode, arm, stages = json.loads(line)
            events = [event for stage in stages for event in stage]
            assert len(stages) == 9 and events and (name, mode, arm) not in rows
            rows[name, mode, arm] = (len(events), sum(n > 0 for _, n in events),
                                    "".join(f"{i} {n}\n" for i, n in events).encode())
    cases = list(dict.fromkeys((n, m) for n, m, _ in rows))
    assert len(cases) == 51 and len(rows) == 153
    rng = random.Random(20261220)
    for block in range(8):
        plan = [(alloc, *case) for case in cases for alloc in ("glibc", "jemalloc")]
        rng.shuffle(plan)
        for alloc, name, mode in plan:
            for pos, idx in enumerate((0, 1, 3, 2)):
                arm = ARMS[(idx + block) % 4]
                count, calls, data = rows[name, mode, "base" if arm == "repeat" else arm]
                rounds = min(16384, max(8, (65536 + count - 1) // count))
                first = int(block >= 4)
                header = f"{int(arm == 'upb')} {rounds} {first} {count}\n".encode()
                yield (alloc, name, mode, block, pos, arm, first, rounds, calls), header + data


def main(path):
    env = os.environ.copy()
    for k in ("LD_PRELOAD", "MALLOC_CONF"):
        env.pop(k, None)
    jem = Path("/usr/lib/x86_64-linux-gnu/libjemalloc.so.2")
    assert jem.is_file()
    with (path / "alloc.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(FIELDS)
        for row, data in schedule(path):
            e = dict(env, LD_PRELOAD=str(jem)) if row[0] == "jemalloc" else env
            out = subprocess.run([path / "replay"], input=data, env=e, capture_output=True, check=True)
            if out.stderr:
                raise RuntimeError(out.stderr)
            real, floor = map(int, out.stdout.split())
            writer.writerow((*row, real, floor))


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
