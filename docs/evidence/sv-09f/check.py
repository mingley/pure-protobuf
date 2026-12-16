"""Check the retained deadline samples from the repository root, without rebuilding."""
import gzip
import hashlib
import itertools
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
import tempfile


def require(ok, field):
    if not ok:
        raise ValueError(field)


here = Path(__file__).resolve().parent
prior = Path("docs/evidence/sv-09e")
pins = json.loads((here / "pins.json").read_text())
for name in ("gate.py", "run.py", "probe.rs", "live.rs", "server.patch", "verify.rs", "stacks.py"):
    folder = here if name in {"server.patch", "verify.rs", "stacks.py"} else prior
    require(hashlib.sha256((folder / name).read_bytes()).hexdigest() == pins["scripts"][name], name)
with gzip.open(here / "samples.json.gz", "rt") as data:
    samples = json.load(data)
routes = ["single", "router"]
ops = ["burst", "tight", "unary"]
caps = [0, 5_000_000]
arms = ["base", "candidate"]
fields = ("repetition", "dispatch", "op", "timeout_us", "calls", "role")


def check(row, key, mode, size):
    require(tuple(row[k] for k in fields) == key, "order or counts")
    require(row["mode"] == mode and row["width"] == 1024 and row["stack_size"] == size,
            "fixture")
    require(row["client_cpu"] == row["server_cpu"] == pins["settings"]["cpus"], "placement")
    require(row["future"] == (3288 if key[2] == "unary" else 4272), "method future")


for mode, name, reps, sizes in (
    ("check", "check", [0], [4]),
    ("cg", "cg1", [0], [32, 128]),
    ("cg", "cg2", [1, 2], [32, 128]),
    ("count", "count", [0, 1, 2], [32, 512]),
):
    expected = (
        (rep, route, op, cap, n + 8, arm)
        for rep, route, op, cap, n in itertools.product(reps, routes, ops, caps, sizes)
        for arm in (arms[::-1] if rep % 2 else arms)
    )
    for key, row in zip(expected, samples[name], strict=True):
        check(row, key, mode, 262144)
    print(name, len(samples[name]), "launches", sum(r["calls"] for r in samples[name]), "calls")

for arm in arms:
    require(samples[arm + "_verify"] == [
        f"router={v} accepted=7 deadline_rejections=1 recovery=true binlog_entries=44"
        for v in ("false", "true")
    ] + [
        f"router={v} log_overrun=deadline_exceeded late_constructors=0 recovery=true"
        for v in ("false", "true")
    ], "metadata or logging control")
for key, result in zip(itertools.product([104, 108, 112, 128], routes, arms),
                       samples["stacks"], strict=True):
    kib, route, arm = key
    require((result["kib"], result["dispatch"], result["role"]) == key, "stack matrix")
    require(result["overflow"] == (kib < 112) and result["code"] == int(kib < 112),
            "stack outcomes")
    cases = [] if kib < 112 else itertools.product(ops, caps)
    for (op, cap), row in zip(cases, result["complete"], strict=True):
        check(row, (0, route, op, cap, 12, arm), "check", kib * 1024)

with tempfile.TemporaryDirectory() as folder:
    for name, digest in pins["raw"].items():
        path = Path(folder) / name
        path.write_text("".join(json.dumps(row) + "\n" for row in samples[path.stem]))
        require(hashlib.sha256(path.read_bytes()).hexdigest() == digest, name)
    cmd = [sys.executable, "-B", prior / "gate.py", Path(folder) / "cg1.jsonl",
           Path(folder) / "cg2.jsonl", Path(folder) / "count.jsonl", "--dispatch", *routes]
    replay = subprocess.check_output(cmd)
require(replay == (here / "both.jsonl").read_bytes(), "different resource summary")
results = list(map(json.loads, replay.splitlines()))
for row in results[:-1]:
    if row["metric"] == "ir":
        print(row["dispatch"], row["op"], row["timeout_us"],
              f"{median(row['base']):.0f} -> {median(row['candidate']):.0f}",
              f"({row['median_change_pct']:+.2f}%)")
print(results[-1]["result"])
