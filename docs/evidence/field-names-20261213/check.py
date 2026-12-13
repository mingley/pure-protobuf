"""Compare generated consumers before and after changing only field names."""
import argparse
import csv
import gzip
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / x) for x in ("packed-construction-20261211", "packed-nine-20261213")]
import measure
import tails

LINKS = ("normal", "shuffled")
CASES = {
    prefix + family + str(n): 10_000 if family == "nested" and prefix != "other" else 50_000
    for family in ("fixed", "nested") for n in (0, 5, 6)
    for prefix in (("",) if not n else ("", "other", "both"))
}


def verify():
    data = {"cases": {}, "sources": {}, "sha256": {}}
    lock = Path("src/tests/proof/codec_benchmark/Cargo.lock")
    data["lock"] = hashlib.sha256(lock.read_bytes()).hexdigest()
    for rev in tails.BUILDS:
        for ext in ("proto", "pbrs.rs", "prost.rs"):
            path = Path(f"{rev}.{ext}")
            data["sources"][str(path)] = [path.stat().st_size, hashlib.sha256(path.read_bytes()).hexdigest()]
        for link in LINKS:
            for mode in ("time", "alloc"):
                exe = f"{link}/{rev}.{mode}"
                data["sha256"][exe] = hashlib.sha256(Path(exe).read_bytes()).hexdigest()
                for case in CASES:
                    line = subprocess.check_output([exe, "verify", case[:-1], case[-1], "1"], text=True)
                    name, p, r, total, raw = line.strip().split(" ", 4)
                    wire = bytes.fromhex(raw[1:-1].replace(",", ""))
                    if name != case:
                        raise ValueError(case)
                    row = data["cases"].setdefault(case, {})
                    for key, value in (("wire", wire.hex()), ("sum", int(total)), (rev, [int(p), int(r)])):
                        if row.setdefault(key, value) != value:
                            raise ValueError(f"inconsistent {case} {key}")
    with open("layout.json", "x") as out:
        json.dump(data, out, indent=2)
        out.write("\n")


def configure(name):
    measure.MODES = {"cpu": 16}
    if name == "short":
        measure.MODES.update(alloc=2, ir=2)
    measure.CASES = {c: n if name == "short" else 4*n for c, n in CASES.items()}


def capture(name):
    configure(name)
    measure.capture(Path(name + ".csv"), "trial")
    latency = tails.capture(tuple(CASES), ".time")
    for row in latency["rows"]:
        row[-1].sort()
    with gzip.GzipFile(name + "-tails.json.gz", "xb", mtime=0) as out:
        out.write(json.dumps(latency, separators=(",", ":")).encode())


def trace_calls():
    # Verify the allocator counters independently in the ordinary timing build.
    from tempfile import TemporaryDirectory
    sys.path.insert(0, str(HERE.parent / "packed-cache-20261212"))
    from allocations import trace

    hashes = {b: hashlib.sha256(Path(b + ".time").read_bytes()).hexdigest() for b in tails.BUILDS}
    rows = []
    with TemporaryDirectory() as tmp:
        for c in CASES:
            for p in tails.PEERS:
                for b in tails.BUILDS:
                    exe = Path(b + ".time").resolve()
                    counts = [trace(exe, p, c[:-1], c[-1], n, Path(tmp) / "cost") for n in (500, 1000)]
                    rows.append([c, p, b, *counts])
    with gzip.GzipFile("calls.json.gz", "xb", mtime=0) as out:
        out.write(json.dumps(dict(sha256=hashes, rows=rows), separators=(",", ":")).encode())


def compare_calls(folder, expected):
    with gzip.open(folder / "calls.json.gz") as f:
        result = json.load(f)
    if result["sha256"] != {b: expected[b + ".time"] for b in tails.BUILDS}:
        raise ValueError("different timing executable")
    with gzip.open(folder / "short.csv.gz", "rt") as f:
        requests = {(r["case"], r["peer"], "trial" if r["variant"] == "new" else "base"):
                    int(r["calls"]) / int(r["iters"]) for r in csv.DictReader(f) if r["mode"] == "alloc"}
    for c, p, b, before, after in result["rows"]:
        # Subtract identical initialization, verification and warmup.
        delta = [after.get(k, 0) - before.get(k, 0) for k in after.keys() | before.keys()
                 if k.startswith(("malloc.", "realloc.", "calloc."))]
        counter = requests.pop((c, p, b))
        if any(n < 0 or n % 500 for n in delta) or sum(delta) / 500 != counter:
            raise ValueError((c, p, b, delta, counter))
    if requests:
        raise ValueError("missing allocator traces")
    print(folder.name, len(result["rows"]), "timing binary allocation counts matched")


def paired(path):
    # The order within each block changes, so use block numbers for pairing.
    with gzip.open(path, "rt") as f:
        cpu = {(r["case"], r["peer"], r["variant"], int(r["block"])): int(r["cpu_ns"])
               for r in csv.DictReader(f) if r["mode"] == "cpu"}
    print("case        CPU change after rename (%) pbrs / Prost    Prost/pbrs CPU base / renamed")
    for c in CASES:
        def ratio(left, right):
            return median(cpu[(c, *left, i)] / cpu[(c, *right, i)] for i in range(measure.MODES["cpu"]))
        shifts = [100 * (ratio((p, "new"), (p, "base")) - 1) for p in measure.PEERS]
        peers = [ratio(("prost", v), ("pbrs", v)) for v in ("base", "new")]
        print(f"{c:14} {shifts[0]:+7.2f} {shifts[1]:+7.2f} {peers[0]:6.3f} {peers[1]:6.3f}")


def replay(data):
    layout = json.loads((data / "layout.json").read_text())
    hashes = layout["sha256"]
    if set(layout["cases"]) != set(CASES) or len(set(hashes.values())) != 8:
        raise ValueError("missing cases or distinct builds")
    print("case        inline bytes, pbrs / Prost before and after rename")
    for c, row in layout["cases"].items():
        print(f'{c:14}', row["base"], row["trial"])
    for link in LINKS:
        expected = {f"{b}.{m}": hashes[f"{link}/{b}.{m}"]
                    for b in tails.BUILDS for m in ("time", "alloc")}
        cpus = set()
        for name in ("short", "long"):
            folder = data / link
            meta = json.loads((folder / (name + ".json")).read_text())
            with gzip.open(folder / (name + "-tails.json.gz")) as f:
                latency = json.load(f)
            if (meta["sha256"] != expected or meta["cpu"] != latency["cpu"] or
                    latency["sha256"] != {b: expected[b + ".time"] for b in tails.BUILDS}):
                raise ValueError("CPU or executable mismatch")
            cpus.add(meta["cpu"])
            print(link, name, "CPU", meta["cpu"], "throttled", meta["cgroup_delta"].get("nr_throttled"))
            configure(name)
            path = folder / (name + ".csv.gz")
            measure.report(path)
            paired(path)
            tails.report(latency, tuple(CASES))
        compare_calls(data / link, expected)
        if len(cpus) != 2:
            raise ValueError("missing second CPU")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--verify", action="store_true", help="check all binaries and record layout.json")
    mode.add_argument("--capture", choices=("short", "long"), help="record one CPU on one link")
    mode.add_argument("--trace", action="store_true", help="trace timing executable allocator calls")
    mode.add_argument("--data", type=Path, default=HERE, help="read a complete capture")
    args = parser.parse_args()
    if args.verify:
        verify()
    elif args.trace:
        trace_calls()
    elif args.capture:
        capture(args.capture)
    else:
        replay(args.data)


if __name__ == "__main__":
    main()
