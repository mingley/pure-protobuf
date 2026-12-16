"""Run in a disposable, uninstrumented git archive of the project."""
import json
from pathlib import Path
import re
import subprocess
import sys

if len(sys.argv) != 1:
    raise SystemExit(__doc__)

src = Path("pbrs-grpc/src")
if Path(".git").exists() or (src / "allocation_probe.rs").exists():
    raise SystemExit("Run this probe once in a disposable git archive")
lib = src / "lib.rs"
client = src / "client/streaming.rs"
common = Path("pbrs-grpc/tests/common/mod.rs")
probe = src / "allocation_probe"
probe.mkdir()
helpers = common.read_text().replace("pbrs_grpc::", "crate::")
(probe / "common.rs").write_text(helpers.replace("../tls_data/", "../../tests/tls_data/"))
probe.with_suffix(".rs").write_text(Path(__file__).with_name("probe.rs").read_text())
lib.write_text(lib.read_text() + "\n#[cfg(test)]\nmod allocation_probe;\n")
needle = "    let mut batch_permit = crate::limits::BytePermit::empty();\n    let mut watch_cancel"
assert client.read_text().count(needle) == 1
marker = '    eprintln!("CL09 RESERVE {:p} {} {}", items.as_ptr(), items.capacity(), std::mem::size_of::<crate::stream::Item<T>>());\n'
client.write_text(client.read_text().replace(needle, marker + needle))
args = ["cargo", "test", "--locked", "-p", "pbrs-grpc", "--lib", "--no-run",
        "--message-format=json-render-diagnostics"]
build = subprocess.check_output(args, text=True)
binary, = [r["executable"] for r in map(json.loads, build.splitlines())
           if r.get("executable") and r["target"]["name"] == "pbrs_grpc"]
cmd = ["valgrind", "--tool=massif", "--trace-malloc=yes", "--massif-out-file=probe.heap",
       binary, "allocation_probe::", "--test-threads=1", "--nocapture"]
with open("probe.trace", "w") as trace:
    subprocess.run(cmd, stdout=trace, stderr=subprocess.STDOUT, check=True)

allocated = {}
rows = []
ptr = changes = None
for line in Path("probe.trace").read_text().splitlines():
    if m := re.search(r" malloc\((\d+)\) = (0x\w+)", line):
        allocated[m[2].lower()] = int(m[1])
    if "CL09 LIVE " in line:
        depth, bidi = line.split()[-2:]
    if "CL09 RESERVE " in line:
        ptr, cap, item = line.split()[-3:]
        assert allocated[ptr] == int(cap) * int(item)
        rows.append(["bidi" if bidi == "true" else "upload", int(depth), allocated[ptr]])
    if "CL09 REFILL " in line:
        depth, fallback, ptr, start = line.split()[-4:]
        changes = []
    if m := re.search(r" realloc\((0x\w+),(\d+)\) = (0x\w+)", line):
        if changes is not None and m[1].lower() == ptr:
            changes.append(int(m[2]))
            ptr = m[3].lower()
    if "CL09 END " in line:
        final, cap, taken = line.split()[-3:]
        assert ptr == final
        rows.append(["fallback" if fallback == "true" else "normal", int(depth),
                     int(start), int(cap), int(taken), changes])
        changes = None
assert len(rows) == 24
print("[\n  " + ",\n  ".join(map(json.dumps, rows)) + "\n]")
