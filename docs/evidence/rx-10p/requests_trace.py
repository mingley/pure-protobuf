"""One optional client fixture probe around RX-10o's verified capture."""
from collections import defaultdict
from hashlib import sha256
from pathlib import Path
import argparse
import gzip
import json
import os
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, "docs/evidence/rx-10o")
import pair
import run
import summarize
from pair import require, wire

# gRPC prefix + nested 1 KiB Payload + four repeated ResponseParameters(size=1024).
REQUEST = 5 + (3 + 3 + 1024) + 4 * (2 + 3)
MAX = 128, 2048


def read_writes(trace):
    trace.seek(0)
    header = trace.read(wire.HEADER.size)
    size, _, connects, _, _, _ = wire.HEADER.unpack(header)
    require(size >= wire.HEADER.size and connects == 1, "client socket")
    body = header + trace.read(size - len(header))
    decoded = wire.unpack(body, bytes(32), b"")
    return dict(connects=connects, **{k: decoded[k] for k in ("calls", "frames", "bytes")})


def intervals(writes, raw, n):
    """End points are successful syscalls, including a split HTTP/2 header."""
    calls, frames = writes["calls"], writes["frames"]
    require(writes["connects"] == 1 and frames and tuple(frames[0]) == (0, 15, 255, 0),
            "connection or HTTP/2 preface")
    require(len(raw["clients"]) == len(raw["streams"]) == n, "stream count")
    pieces = pair.K["partition"](calls, frames, writes["bytes"])
    first, last = {}, {}
    for i, span in enumerate(pieces):
        for j, _, _ in span:
            first.setdefault(j, i)
            last[j] = i
    groups = defaultdict(list)
    for j, (sid, length, kind, flags) in enumerate(frames[1:], 1):
        if (kind, flags, length) == (8, 0, 4):
            continue
        if not sid:
            require(kind in (4, 6, 7), "unexpected connection control")
            continue
        require(kind in (0, 1) and length >= 0, "unexpected request frame")
        groups[sid].append(j)
    require(list(groups) == list(range(1, 2*n, 2)), "missing or reordered request IDs")
    by_id = {}
    for sid, indexes in groups.items():
        h, *data = indexes
        require(tuple(frames[h][2:]) == (1, 4) and data and sum(frames[j][1] for j in data) == REQUEST
                and all(tuple(frames[j][2:]) == (0, 0) for j in data[:-1])
                and tuple(frames[data[-1]][2:]) == (0, 1), "invalid request body or flags")
        client, stage = raw["clients"][sid//2], raw["streams"][sid//2]
        # First HEADERS byte, syscall finishing HEADERS, syscall finishing END_STREAM.
        a, b, c = calls[first[h]], calls[last[h]], calls[last[data[-1]]]
        require(client[0] == sid and client[1] <= a[0] <= b[0] <= stage[0]
                and b[0] <= c[0] <= stage[1], "client/server order")
        by_id[sid] = (a[0], b[0], b[1], c[0], c[1])
    return by_id


def launch(out, job, n, probe):
    if job[-1] != "trace":
        return run.launch(out, job, n)
    # Inside launch the sole subprocess.run is the client. The server and
    # its socket observer run via an independent Popen with their own FD.
    original = run.subprocess.run
    with tempfile.TemporaryFile() as trace:
        fd = trace.fileno()
        trace.truncate(32 + (8*n + 512)*wire.CALL.size + (6*n + 512)*wire.FRAME.size)
        def measured(argv, **kwargs):
            require(argv[0] == out / "obs" and argv[1:-1] == run.commands(job, n)[1][1:]
                    and argv[-1].startswith("--server_addr=127.0.0.1:"), "client arguments")
            kwargs["env"] = dict(kwargs["env"], LD_PRELOAD=str(probe), RX10P_TRACE_FD=str(fd))
            return original(argv, pass_fds=(fd,), **kwargs)
        with patch.object(run.subprocess, "run", measured):
            row = run.launch(out, job, n)
        row["request"] = read_writes(trace)
        intervals(row["request"], row["raw"], n)
        return row


def capture(out, probe, dest, count, blocks, trace_only):
    require(count in MAX and 1 <= blocks <= 6, "workload")
    require(not os.environ.get("LD_PRELOAD") and not any(k.startswith(("RX10", "RX_CLIENT_", "RX_STEPS"))
            for k in os.environ), "instrumentation already set")
    def hashes():
        return run.hashes(out), sha256(probe.read_bytes()).hexdigest()
    h, client = hashes()
    require(len(set(h.values())) == 3, "binaries")
    cfg = dict(pin=run.PIN, hashes=h, client_probe=client, cpus=sorted(os.sched_getaffinity(0)),
               count=count, workers=2, blocks=blocks, trace_only=trace_only, begin=run.compare.cpu())
    with gzip.open(dest, "xt", compresslevel=3) as log:
        def emit(o):
            log.write(json.dumps(o, separators=(",", ":")) + "\n")
            log.flush()
        emit(cfg)
        for job in run.schedule(blocks, trace_only):
            row = launch(out, job, count, probe)
            tail = run.check(row, job, count)
            print(*job, "p99 us", round(row["metrics"][run.FIRST]["p99_nanos"]/1000, 1),
                  "selected", len(tail), flush=True)
            emit(row)
            del row
        require(hashes() == (h, client), "executables changed")
        emit(dict(end=run.compare.cpu()))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("out", type=Path)
    p.add_argument("probe", type=Path)
    p.add_argument("dest", type=Path)
    p.add_argument("--count", type=int, choices=MAX, default=2048)
    p.add_argument("--blocks", type=int, choices=range(1, 7), default=6)
    p.add_argument("--trace-only", action="store_true")
    a = p.parse_args()
    capture(a.out.resolve(), a.probe.resolve(), a.dest, a.count, a.blocks, a.trace_only)
