"""x86-64: inspect the complete-call probe's emitted server poll functions.

Report immediate argument loads preceding a call annotated by objdump as
memcpy. This checks the 664-byte inbound record specifically. Indirect
function-pointer copies, inline loads and stores are not counted.
"""
import json
import re
import subprocess
import sys
from pathlib import Path


def output(*args):
    return subprocess.check_output(args, text=True)


for row in map(json.loads, Path(sys.argv[1]).read_text().splitlines()):
    if row["method"] in ("main", "write_bidi_response"):
        continue
    binary = f"{row['role']}/time"
    pc = row["address"]
    size = next(
        int(line.split()[1], 16)
        for line in output("nm", "-S", "--defined-only", binary).splitlines()
        if line.startswith(pc + " ")
    )
    body = output(
        "objdump", "-d", "--no-show-raw-insn", f"--start-address=0x{pc}",
        f"--stop-address={int(pc,16) + size}", binary,
    )
    row["direct_memcpy_bytes"] = [
        int(n, 16) for n in re.findall(
            r"mov\s+\$0x([0-9a-f]+),%edx\n(?:.*\n){0,2}?.*call.*<memcpy@", body
        )
    ]
    row["code_bytes"] = size
    print(json.dumps(row))
