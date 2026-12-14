"""Capture paired timings and independent allocation and instruction counts on Linux."""
from collections import Counter
import gzip
import hashlib
import json
import os
from pathlib import Path
from subprocess import check_output

from report import CASES, SIDES, orders

out = Path("results")
out.mkdir()


def run(*args):
    return check_output(args, text=True).strip()


def counters():
    return {k: int(v) for k, v in (row.split() for row in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())}


def profile(path):
    """Sum self costs once. The line following calls= belongs to the callee."""
    own = Counter()
    edge = False
    lines = path.read_text().splitlines()
    assert "desc: Trigger: --dump-after=reflection_screen::batch" in lines
    assert "events: Ir" in lines and "positions: line" in lines
    total, = (int(row.split()[1]) for row in lines if row.startswith("summary: "))
    for line in lines:
        if line.startswith("fn="):
            symbol = line[3:].split("'")[0]
        elif line.startswith("calls="):
            edge = True
        elif line[:1].isdigit():
            if not edge:
                own[symbol] += int(line.split()[1])
            edge = False
    assert total == sum(own.values()) and total > 0
    return dict(own.most_common())


def batch(side):
    rows = run("valgrind", "--tool=callgrind", "--quiet", "--compress-pos=no",
               "--compress-strings=no", "--separate-callers=32",
               "--dump-before=reflection_screen::batch", "--dump-after=reflection_screen::batch",
               f"--callgrind-out-file={side}.cg", "./clocked", "cost", side, *CASES).splitlines()
    alloc = run("./metered", "alloc", side, *CASES).splitlines()
    result = {}
    for i, (key, row, measured) in enumerate(zip(CASES, rows, alloc, strict=True), 1):
        name, size, requests, requested = measured.split()
        assert name == key and row.split() == [key, size]
        path = Path(f"{side}.cg.{2*i}")
        result[key] = {"bytes": int(size), "requests": int(requests), "requested": int(requested),
                       "ir_256": profile(path)}
        if key == "ids":
            run("python3", "-B", "flame.py", path)
            path.with_suffix(".svg").rename(out / f"{side}.svg")
    return result


assert len(os.sched_getaffinity(0)) == 1, "pin this run with taskset"
bad = sorted(Path(".").glob("*.bad"))
assert len(bad) == 3 and set(CASES) == {p.stem for p in Path(".").glob("*.bin")}
verify = [run(f"./{binary}", "check", "both", *CASES, *bad) for binary in ("clocked", "metered")]
assert verify[0] == verify[1]
artifacts = [Path(p) for p in ("clocked", "metered", "cases.fds", "probe/Cargo.lock", "probe/src/main.rs")]
data = {
    "source": os.environ["BASE"], "sizes": verify[0],
    "versions": [run(*cmd.split(), "--version") for cmd in ("rustc", "protoc", "valgrind", "python3")],
    "cpu": next(l.split(": ")[1] for l in Path("/proc/cpuinfo").read_text().splitlines()
                if l.startswith("model name")),
    "affinity": sorted(os.sched_getaffinity(0)), "quota": Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
    "sha256": {str(p): hashlib.sha256(p.read_bytes()).hexdigest()
               for p in [*artifacts, *sorted(Path(".").glob("*.bin")), *bad]},
    "cost": {side: batch(side) for side in SIDES},
    "timing": [],
}
data["before"] = counters()
for sides, cases in orders():
    pair = {}
    for side in sides:
        rows = run("./clocked", "time", side, *cases).splitlines()
        pair[side] = {key: list(map(int, values)) for key, *values in map(str.split, rows)}
    data["timing"].append(pair)
data["after"] = counters()
(out / "data.json.gz").write_bytes(gzip.compress(json.dumps(data).encode(), mtime=0))
