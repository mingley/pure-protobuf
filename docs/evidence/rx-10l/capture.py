"""Observe one HTTP/2 connection at a time. Reuse the fixed RX-10j client."""
from hashlib import sha256
import json
import lzma
import os
from pathlib import Path
from runpy import run_path
import struct
import sys
import tempfile
import time
from unittest.mock import patch

sys.path.insert(0, "docs/evidence/rx-10j")
import compare
COUNT = 2048
compare.COUNT = COUNT
totals = run_path("docs/evidence/rx-10j/trace.py")["totals"]
sys.path.pop(0)
require = compare.require
CASES = ("slots8", "slots1")
COMMANDS = {case: compare.commands(case) for case in CASES}
STREAM = struct.Struct("<35Q")
POLL = struct.Struct("<17Q")


def jobs():
    # Balance each launch position and preceding arm. Same client throughout.
    for block, order in enumerate(compare.orders):
        for case in CASES[::1 if block % 2 == 0 else -1]:
            for arm in order:
                yield [block, case, compare.ARMS[arm]]


def run(stock, probe, job):
    if job[2] != "ab-trial":
        return compare.run(stock, stock, job)
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "stages"
        raw = {}

        def observe(payload):
            a, b, c, n = struct.unpack_from("<4Q", payload)
            end = 32 + n * POLL.size
            raw["wakes"] = [a, b, c]
            raw["polls"] = list(POLL.iter_unpack(payload[32:end]))
            require(len(raw["polls"]) == n, "truncated poll")
            raw["grants"] = [t for t, in struct.iter_unpack("<Q", payload[end:])]
            for _ in range(500):
                if path.is_file():
                    break
                time.sleep(.01)
            raw["streams"] = list(STREAM.iter_unpack(path.read_bytes()))
            require(len(raw["streams"]) == COUNT, "incomplete streams")

        with patch.dict(os.environ, RX10_STAGES=str(path), RX10_COUNT=str(COUNT)):
            row = compare.run(stock, probe, job, observe)
        row["raw"] = raw
        return row


def capture(out, stock, probe):
    require(not out.exists() and not os.environ.get("LD_PRELOAD"), "output or environment")
    def hashes():
        return [sha256(p.read_bytes()).hexdigest() for p in (stock, probe)]
    data = dict(hashes=hashes(), workers=2, cpus=sorted(os.sched_getaffinity(0)),
                commands=COMMANDS, start=compare.cpu(), rows=[])
    for job in jobs():
        row = run(stock, probe, job)
        compare.check(row, job)
        data["rows"].append(row)
        if "raw" in row:
            print(*job[:2], "deferred", sum(s[18] > 0 for s in row["raw"]["streams"]), flush=True)
    data["end"] = compare.cpu()
    require(data["hashes"] == hashes(), "binaries changed")
    with lzma.open(out, "xt", preset=2) as stream:
        json.dump(data, stream, separators=(",", ":"))


if __name__ == "__main__":
    out, stock, probe = (Path(arg).resolve() for arg in sys.argv[1:])
    capture(out, stock, probe)
