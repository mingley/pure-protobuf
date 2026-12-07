"""Regenerate external wire controls with the pinned protoc, then verify each copy."""

import os
import subprocess
import sys
from pathlib import Path


work = Path(sys.argv[1]).resolve()
peer = Path(sys.argv[2]).resolve() if len(sys.argv) == 3 else work / "copy-cpp"
protoc = work / "sysroot/bin/protoc"
env = {**os.environ, "LD_LIBRARY_PATH": str(work / "sysroot/lib")}
name = 'name: "' + 'h' * 1024 + '"'
fixtures = {
    "empty": ("Empty", ""),
    "scalars": ("Scalars", "id:7 seq:3 ok:true status:STATUS_OK ts:1700000000 lat:1.5"),
    "name": ("Name", name),
    "name8": ("Name", name),
    "node4": ("Node", "n:1 child:{n:2 child:{n:3 child:{n:4}}}"),
}
out = work / "wires"
out.mkdir(exist_ok=True)
for shape, (message, text) in fixtures.items():
    wire = subprocess.check_output(
        [protoc, "-I.", "--encode=cases." + message, "codec_cases.proto"],
        cwd=work, env=env, input=text.encode("ascii"),
    )
    path = out / (shape + ".bin")
    path.write_bytes(wire)
    subprocess.run([peer, "--verify", shape, path], check=True)

bad = out / "wrong-scalars.bin"
bad.write_bytes((out / "scalars.bin").read_bytes()[:-1])
result = subprocess.run([peer, "--verify", "scalars", bad], capture_output=True)
if result.returncode != 1 or b"wire mismatch" not in result.stderr:
    raise RuntimeError(f"wrong wire was not rejected: {result!r}")
print("verified mismatch rejection")
