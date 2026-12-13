"""Count instructions spent inside the prefix helper versus the surrounding read."""
from hashlib import sha256
import json
from pathlib import Path
import re
from subprocess import check_output
from tempfile import TemporaryDirectory


def measure(executable, op):
    with TemporaryDirectory() as tmp:
        path = Path(tmp, "trace.cg")
        check_output(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                      "--toggle-collect=packed_window", "--separate-callers=32",
                      "--compress-strings=no", "--compress-pos=no",
                      "--callgrind-out-file=" + str(path), executable, "pbrs", op, "256", "1000"])
        raw = path.read_text()
    total = int(re.search(r"^totals: (\d+)$", raw, re.M)[1])
    if not total or f"summary: {total}\n" not in raw:
        raise ValueError("incomplete profile")
    pattern = r"^cfn=pbrs::wire::decode_nine_run.*packed_window.*\ncalls=(\d+).*\n\d+ (\d+)"
    edges = re.findall(pattern, raw, re.M)
    return {"total": total, "calls": sum(int(n) for n, _ in edges),
            "inside_helper": sum(int(n) for _, n in edges)}


output = {}
for variant in ("base", "trial"):
    executable = Path("controls", variant + ".time")
    output[variant] = {"sha256": sha256(executable.read_bytes()).hexdigest()}
    for op in ("readnine", "readsix", "readlarge", "readrange", "readmixed", "readpairs"):
        output[variant][op] = measure(executable, op)
print(json.dumps(output, indent=2))
