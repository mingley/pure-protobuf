"""Run the optional Linux socket observer smoke test in a temporary directory."""
import errno
import os
from pathlib import Path
import subprocess
import tempfile

from capture import CALL, FRAME, HEADER
from report import partition


def check():
    with tempfile.TemporaryDirectory() as tmp, tempfile.TemporaryFile() as log:
        binary = Path(tmp) / "smoke"
        subprocess.run(["cc", "-O2", "-Wall", "-Wextra", "-Werror", "-pthread",
                        Path(__file__).with_name("smoke.c"), "-o", binary], check=True)
        log.truncate(1 << 20)
        fd = log.fileno()
        env = dict(os.environ, RX10K_TRACE_FD=str(fd))
        with subprocess.Popen([binary, "load-server", "--port=0", "--transport=native",
                               "--codec=prost", "--compression=identity", "--response-channel-depth=8"],
                              env=env, pass_fds=[fd]) as proc:
            assert proc.wait(timeout=5) == 0
        log.seek(0)
        blob = log.read()
    assert b"continuationtest" not in blob
    size, total, accepts, calls, nframes, unfinished = HEADER.unpack_from(blob)
    assert (accepts, total, nframes, unfinished) == (1, 52 + 65536, 5, 0)
    off = HEADER.size
    rows, frames = [], []
    for _ in range(calls):
        row = CALL.unpack_from(blob, off)
        off += CALL.size
        assert row[5] == proc.pid
        for _ in range(row[-1]):
            frames.append(FRAME.unpack_from(blob, off))
            off += FRAME.size
        rows.append(row)
    assert off == size
    assert frames == [(0, 0, 4, 0), (1, 16, 0, 0), (1, 0, 1, 5), (3, 0, 1, 4), (3, 65527, 0, 0)]
    assert [r[-1] for r in rows[:5]] == [0, 1, 0, 3, 0]
    assert [r[-2] for r in rows[:5]] == [1, 2, 3, 4, 5]
    assert [r[6] for r in rows if r[6]] == [errno.EAGAIN, errno.EPIPE]
    assert 0 < rows[5][4] < rows[5][3]
    partition(rows, frames, total)
    print(f"Verified {calls} writes, {nframes} frames and {total} accepted bytes.")


if __name__ == "__main__":
    check()
