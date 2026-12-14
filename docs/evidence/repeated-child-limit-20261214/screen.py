"""Compare the same field consumer across generated Rust reservations."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import hashlib
import json
import subprocess
import tempfile

BUILDS = ("current", "cap", "fifth", "prost")
# Report the two-sided cases plus only the immediate neighbors needed to
# expose the reservation and subsequent edit thresholds.
CASES = [
    (f"share{field}after", n, op)
    for field in ("low", "high")
    for n in (4, 5, 6, 126, 127, 128, 129, 256)
    for op in ("parse", "append", "merge", "both")
] + [
    (mode, n, op)
    for mode, counts in (
        ("sharehighsplit", (5, 32, 64)),
        ("sharehighdouble", (4, 5)),
        ("sharehighbefore", (5, 129)),
        ("sharehighonly", (5, 129, 256)),
        ("sharehighvaryafter", (4, 5, 6)),
        ("sharehighemptyafter", (5,)),
        ("slicelowafter", (5, 129)),
        ("slicehighafter", (5, 129)),
    )
    for n in counts for op in ("parse", "both")
] + [
    ("sharehighafter", n, op) for n in (4, 5, 6, 129)
    for op in ("read", "write")
]
PROFILE = {
    (f"share{field}after", n, "parse")
    for field in ("low", "high") for n in (4, 5, 6, 129)
} | {
    ("sharehighafter", 127, "both"), ("sharehighafter", 128, "append"),
    ("sharehighsplit", 32, "parse"), ("sharehighonly", 256, "parse"),
}


def command(label, case, ext, count):
    mode, n, op = case
    build, peer = ("current", "prost") if label == "prost" else (label, "pbrs")
    return [f"./{build}/field.{ext}", peer, op, mode, str(n), str(count)]


def measure(job):
    label, case = job
    n = 1000
    raw = subprocess.check_output(command(label, case, "alloc", n), text=True)
    _, _, calls, size = map(int, raw.strip().split(","))
    assert calls % n == size % n == 0
    row = {"calls": calls // n, "bytes": size // n}
    if case in PROFILE:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "profile"
            subprocess.check_output([
                "valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                "--toggle-collect=packed_window", f"--callgrind-out-file={path}",
                *command(label, case, "time", n),
            ])
            totals = [int(line.split()[1]) for line in path.read_text().splitlines()
                      if line.startswith("totals: ")]
            assert len(totals) == 1 and totals[0] > 0
            row["instructions"] = totals[0] / n
    return row


def binaries():
    hashes = {str(p): hashlib.sha256(p.read_bytes()).hexdigest()
              for label in BUILDS[:-1] for p in sorted(Path(label).glob("field.*"))}
    if len(hashes) != 6:
        raise ValueError("expected separate timing and allocation binaries for all three builds")
    return hashes


def capture():
    jobs = [(label, case) for case in CASES for label in BUILDS]
    hashes = binaries()
    with ThreadPoolExecutor(max_workers=2) as pool:
        values = dict(zip(jobs, pool.map(measure, jobs), strict=True))
    return {"sha256": hashes, "rows": [
        {"mode": mode, "children": n, "operation": op,
         **{k: values[k, (mode, n, op)] for k in BUILDS}}
        for mode, n, op in CASES
    ]}


if __name__ == "__main__":
    print(json.dumps(capture(), indent=1))
