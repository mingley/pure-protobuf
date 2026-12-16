"""Follow up on RPCs that suspended before handler entry. Native server only."""
import argparse
import gzip
import json
import os
from pathlib import Path
from struct import Struct
import subprocess
import tempfile

from polls import ENTRY, HERE, PIN, STAGES, check, decode, require

EXTENDED = Struct("<17Q")
F = STAGES["F"]


def jobs():
    for job in F["jobs"](False):
        if job[2:] == ("native", True):
            yield job


def capture(stock, instrumented, output):
    require(not os.environ.get("LD_PRELOAD"), "unexpected preload")
    data = dict(source=PIN, stock=STAGES["digest"](stock), traced=STAGES["digest"](instrumented),
                cpus=sorted(os.sched_getaffinity(0)), rows=[], count=4096)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        observer = folder / "observer.so"
        subprocess.run(["cc", "-O2", "-Wall", "-Wextra", "-Werror", "-shared", "-fPIC", "-pthread",
                        STAGES["SOCKET"] / "socket.c", "-o", observer], check=True)
        data["start"] = STAGES["cpu"]()
        for job in jobs():
            flags = []

            def read(trace, marks, count):
                rows = list(EXTENDED.iter_unpack(marks))
                calls = decode(trace, b"".join(ENTRY.pack(*r[:14]) for r in rows), count)
                for c, r in zip(calls, rows, strict=True):
                    flags.append([int(c.observed), c.polls, *r[14:]])
                return calls

            row = STAGES["run"](stock, instrumented, observer, job, data["count"], folder, read)
            check(row, job, data["count"])
            # Keep individual poll observations, not a second timing dataset.
            row["spans"] = []
            data["rows"].append(dict(row, flags=flags))
        data["end"] = STAGES["cpu"]()
    require(STAGES["digest"](stock) == data["stock"] and
            STAGES["digest"](instrumented) == data["traced"], "binary changed")
    with output.open("xb") as out:
        out.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def validate(flags, count):
    require(len(flags) == count, "missing events")
    for observed, polls, entry, available, handler in flags:
        require(all(type(x) is int for x in (observed, polls, entry, available, handler)) and
                observed in (0, 1) and available in (0, 1) and 1 <= entry <= handler <= polls,
                "invalid poll markers")


def report(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    count = data["count"]
    require(data["source"] == PIN and data["stock"] != data["traced"] and count == 4096, "capture")
    print(PIN, len(data["rows"])*count, "successful calls on CPUs", data["cpus"],
          data["end"]["nr_throttled"]-data["start"]["nr_throttled"], "throttles")
    print("block depth | DATA by first poll, select in first poll, no budget, later handler, mismatches | late DATA")
    for row, job in zip(data["rows"], jobs(), strict=True):
        require(tuple(row["job"]) == job, "schedule")
        stock_job = (*job[:-1], False)
        F["check"](dict(row, job=stock_job, events=None), stock_job, count)
        validate(row["flags"], count)
        early = [r for r in row["flags"] if r[0]]
        print(*job[:2], len(early), sum(r[2] == 1 for r in early), sum(not r[3] for r in early),
              sum(r[4] > r[2] for r in early), sum((not r[3]) != (r[4] > r[2]) for r in early),
              count - len(early))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", type=Path, nargs=2, metavar=("STOCK", "TRACED"))
    parser.add_argument("--data", type=Path, default=HERE / "budget.json.gz")
    args = parser.parse_args()
    if args.capture:
        capture(*(p.resolve() for p in args.capture), args.data)
    report(args.data)
