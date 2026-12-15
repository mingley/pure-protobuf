"""Follow the same allocation through growth in generated Nested parsers."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def inputs():
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    buf = (data / "nested.pb").read_bytes()
    if hashlib.sha256(buf).hexdigest() != "b3ef138e55613ea57183355cda2e4e939f2d4c8f61fcfdf5b63db2ddbf1b56dc":
        raise ValueError("unexpected nested.pb")
    # This exact fixture has only one-byte top-level tags and lengths.
    pos, widths, hint = 0, [], None
    while pos < len(buf):
        tag, n = buf[pos:pos+2]
        pos += 2 + n
        assert tag in (10, 18, 26, 34) and n < 128 and pos <= len(buf)
        if tag == 34:
            widths.append(n)
            if hint is None:
                hint = 1 + (len(buf)-pos)//(n+4)
    print("Child widths", widths, "initial estimate", hint)
    return data


def trace(root, data, role, case):
    exe = root / role / "count"
    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "events"
        args = ["valgrind", "--tool=massif", "--trace-malloc=yes",
                f"--massif-out-file={tmp}/heap", f"--log-file={log}",
                exe, data, case, "slice-drop", "1", "pbrs"]
        calls, total, samples = map(int, subprocess.check_output(args, text=True).split())
        if samples != 1:
            raise ValueError(case)
        events = log.read_text()
    # Locate the counted operation by matching both request count and bytes.
    chunks = re.findall(r"\b(malloc|realloc)\((?:(0x[\da-fA-F]+),)?(\d+)\) = (0x[\da-fA-F]+)", events)
    candidates = []
    for i in range(len(chunks) - calls + 1):
        rows = chunks[i:i+calls]
        if sum(int(row[2]) for row in rows) != total:
            continue
        links = [(int(a[2]), int(b[2])) for j, a in enumerate(rows) for b in rows[j+1:]
                 if a[0] == "malloc" and b[0] == "realloc" and a[3] == b[1]]
        if links:
            candidates.append(links)
    if len(candidates) != 1 or len(candidates[0]) != 1:
        raise ValueError((role, case, candidates))
    print(role, case, "requests", calls, "bytes", total, "growth", *candidates[0][0])


if __name__ == "__main__":
    data = inputs()
    for role in ("stock", "base", "trial"):
        for case in ("nested", "nested-none"):
            trace(Path(sys.argv[1]), data, role, case)
