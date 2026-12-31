"""Count user-space instructions per operation with callgrind.

usage: instructions.py BINARY {codec|rpc} [CODEC,...] [SHAPE,...]

Each cell runs twice with different counts, so the difference leaves out
startup. codec counts one in-process step. rpc counts the whole server
process for sequential calls and does not see the kernel.
"""
import re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

binary, mode = sys.argv[1:3]
codecs = sys.argv[3].split(",") if len(sys.argv) > 3 else ["prost", "fast", "pbrs", "before", "raw"]
shapes = sys.argv[4].split(",") if len(sys.argv) > 4 else ["tiny", "typical", "list", "packed", "stream"]
steps = ["request_build_encode", "request_decode", "server", "reply_build", "reply_build_encode", "reply_decode_read"]
grind = ["valgrind", "--tool=callgrind", "--callgrind-out-file=/dev/null"]

def count(arguments):
    log = Path(tempfile.mkstemp()[1])
    tool = grind + [f"--log-file={log}"]
    if mode == "codec":
        command = tool + [binary, "step"] + arguments[1:] + [arguments[0]]
    else:
        command = [binary, "calls"] + arguments + tool
    subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
    total = int(re.search(r"Collected : (\d+)", log.read_text()).group(1))
    log.unlink()
    return total

def cell(key):
    low, high = (200, 1200) if key[1] in ("list", "stream", "packed") else (500, 3500)
    return (count([str(high), *key]) - count([str(low), *key])) / (high - low)

keys = [(c, s, *([t] if mode == "codec" else [])) for s in shapes for t in (steps if mode == "codec" else [""]) for c in codecs]
with ThreadPoolExecutor(2 if mode == "codec" else 1) as pool:
    print("shape,step,codec,instructions" if mode == "codec" else "shape,codec,server_instructions")
    for key, value in zip(keys, pool.map(cell, keys)):
        print(",".join([key[1], *key[2:], key[0], f"{value:.0f}"]), flush=True)
