"""Capture one plain HTTP/2 connection per run on Linux. No message contents."""
from hashlib import sha256
import json
import lzma
import os
from pathlib import Path
from runpy import run_path
import select
import signal
import struct
import subprocess
import sys
import tempfile
import time

# Reuse RX-10j's metric, workload and budget validators for a smaller trace.
sys.path.insert(0, "docs/evidence/rx-10j")
import compare
COUNT = 2048
compare.COUNT = COUNT
J = run_path("docs/evidence/rx-10j/trace.py")
sys.path.pop(0)
require = compare.require
CASES = ("slots8", "slots1")
COMMANDS = {key: compare.commands(key) for key in CASES}
HEADER = struct.Struct("<QQIIII")
CALL = struct.Struct("<QQQQqIIII")
FRAME = struct.Struct("<IIBBxx")
MARKS = struct.Struct("<18Q")
POLL = struct.Struct("<17Q")


def jobs():
    for block in range(4):
        for case in CASES[::1 if block % 2 == 0 else -1]:
            yield [block, case, "ab-trial"]


def unpack(io, budget, stages):
    size, total, accepts, count, frames, unfinished = HEADER.unpack_from(io)
    require(size == len(io) and accepts == 1 and not unfinished, "incomplete socket")
    calls, parts = [], []
    p = HEADER.size
    for _ in range(count):
        call = CALL.unpack_from(io, p)
        calls.append(call)
        p += CALL.size
        end = p + call[-1] * FRAME.size
        parts.extend(FRAME.iter_unpack(io[p:end]))
        p = end
    require(p == size and len(parts) == frames, "frame count")
    a, b, c, n = struct.unpack_from("<4Q", budget)
    end = 32 + n * POLL.size
    polls = list(POLL.iter_unpack(budget[32:end]))
    grants = [t for t, in struct.iter_unpack("<Q", budget[end:])]
    require(len(polls) == n, "poll count")
    return dict(wakes=[a, b, c], polls=polls, grants=grants, bytes=total, calls=calls,
                frames=parts, streams=list(MARKS.iter_unpack(stages)))


def run(client, server, observer, job):
    serve, load = COMMANDS[job[1]]
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryDirectory() as d, tempfile.TemporaryFile() as trace:
        root = Path(d)
        stages, budget = root / "stages", root / "budget"
        fd = trace.fileno()
        trace.truncate(32 + (16 * COUNT + 1024) * CALL.size + (12 * COUNT + 512) * FRAME.size)
        extra = dict(env, RX10K_TRACE_FD=str(fd), LD_PRELOAD=str(observer),
                     RX10_STAGES=str(stages), RX_STEPS=str(budget), RX10_COUNT=str(COUNT))
        with subprocess.Popen([server, *serve[1:]], cwd=d, stdout=subprocess.PIPE, text=True,
                              env=extra, pass_fds=(fd,)) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], "timeout")
                line = proc.stdout.readline()
                require(line.startswith("READY "), f"readiness: {proc.poll()}")
                ready = dict(word.split("=", 1) for word in line.split()[1:])
                addr = ready.pop("addr")
                require(addr == "127.0.0.1:" + ready.pop("port"), "address")
                subprocess.run([client, *load[1:], "--server_addr=" + addr], cwd=d, env=env,
                               stdout=subprocess.DEVNULL, check=True, timeout=30)
                proc.send_signal(signal.SIGUSR1)
                for _ in range(500):
                    if stages.exists() or proc.poll() is not None:
                        break
                    time.sleep(.01)
                require(stages.is_file() and budget.is_file(), "missing snapshot")
            finally:
                compare.bench["stop"](proc)
        trace.seek(0)
        size, = struct.unpack("<Q", trace.read(8))
        trace.seek(0)
        raw = unpack(trace.read(size), budget.read_bytes(), stages.read_bytes())
        metrics = compare.compact(json.loads((root / "metrics.json").read_text()))
        row = dict(job=job, metrics=metrics, ready=ready, raw=raw)
        compare.check(row, job)
        return row


def capture(out, binaries):
    require(not out.exists() and not os.environ.get("LD_PRELOAD"), "output or environment")
    def hashes():
        return [sha256(p.read_bytes()).hexdigest() for p in binaries]
    data = dict(hashes=hashes(), workers=2, commands=COMMANDS, cpus=sorted(os.sched_getaffinity(0)),
                start=compare.cpu(), rows=[])
    for job in jobs():
        row = run(*binaries, job)
        data["rows"].append(row)
        print(job[:2], {k: len(v) for k, v in row["raw"].items() if k != "bytes"}, flush=True)
    data["end"] = compare.cpu()
    require(data["hashes"] == hashes(), "binaries changed")
    with lzma.open(out, "xt", preset=2) as stream:
        json.dump(data, stream, separators=(",", ":"))


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit("usage: capture.py OUTPUT.xz CLIENT SERVER OBSERVER.so")
    capture(Path(sys.argv[1]), [Path(p).resolve() for p in sys.argv[2:]])
