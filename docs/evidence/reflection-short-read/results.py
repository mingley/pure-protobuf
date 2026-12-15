"""Record and replay interleaved runtime descriptor reads on Linux."""
import gzip
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
BASE = "ac45cd913d978b866dd717feec9c18e589d899d8"
UPDATED = "f8794cafea8f8ce538c258ef7d8c3495e065997c"
CASES = [f"{shape}.{size}" for shape in ("one", "scalar", "nested", "words")
         for size in ("first", "second", "2", "8", "64")]


def run(*args):
    return subprocess.check_output(args, text=True).strip()


def save(path, data):
    Path(path).write_bytes(gzip.compress(json.dumps(data).encode(), mtime=0))


def load(path):
    return json.loads(gzip.decompress(Path(path).read_bytes()))


def cost(pin, side, label):
    program = "./" + pin + "-"
    symbol = "reflection_screen::batch"
    rows = run("taskset", "-c", "4", "valgrind", "--tool=callgrind", "--quiet",
               "--compress-pos=no", "--compress-strings=no", "--separate-callers=32",
               "--dump-before=" + symbol, "--dump-after=" + symbol, "--callgrind-out-file=cost",
               program + "clocked", "cost", side, "1", "forward").splitlines()
    assert rows == CASES
    memory = run(program + "metered", "alloc", side, "1", "forward").splitlines()
    values = {}
    for i, (key, row) in enumerate(zip(CASES, memory, strict=True), 1):
        case, requests, size = row.split()
        assert key == case
        path = Path(f"cost.{2*i}")
        text = path.read_text()
        assert "desc: Trigger: --dump-after=" + symbol in text and "events: Ir" in text
        total, = (int(line.split()[1]) for line in text.splitlines() if line.startswith("summary: "))
        values[key] = [total, int(requests), int(size)]
        if key == "one.8":
            run("python3", "-B", "flame.py", path)
            path.with_suffix(".svg").rename(label + ".svg")
    return values


def counters():
    return {name: int(n) for name, n in map(str.split, Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())}


def time_group(pin, side, readers, reverse):
    cmd = ("taskset", "-c", "4" if readers == 1 else "1-4", "./" + pin + "-clocked",
           "time", side, str(readers), "reverse" if reverse else "forward")
    rows = run(*cmd).splitlines()
    return {key: list(map(int, times)) for key, *times in map(str.split, rows)}


def timing(programs, count):
    # Rotate starts. Run every order again with cases and readers reversed.
    blocks = []
    start = counters()
    for i in range(count):
        shift = i % len(programs)
        order = list(programs)
        order = order[shift:] + order[:shift]
        reverse = i % (2 * len(programs)) >= len(programs)
        block = {}
        for n in ((4, 1) if reverse else (1, 4)):
            block[n] = {name: time_group(*programs[name], n, reverse)
                        for name in (order[::-1] if reverse else order)
                        if n == 4 or not name.endswith("wrapper")}
        blocks.append(block)
    return {"start": start, "end": counters(), "blocks": blocks}


def hash_files(paths):
    return {s: hashlib.sha256(Path(s).read_bytes()).hexdigest() for s in paths}


def capture(programs):
    costs = {name: cost(pin, side, name) for name, (pin, side) in programs.items()
             if not name.endswith("wrapper")}
    paths = ["probe/Cargo.lock", "probe/src/main.rs", "mix.fds",
             "one.bin", "scalar.bin", "nested.bin", "words.bin"]
    for pin in sorted(set(pin for pin, side in programs.values())):
        paths += [pin + "-clocked", pin + "-metered"]
    return dict(programs=programs, sha256=hash_files(paths), cost=costs,
                cpu=next(line.split(": ")[1] for line in Path("/proc/cpuinfo").read_text().splitlines()
                         if line.startswith("model name")),
                quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
                versions=[run(tool, "--version") for tool in ("rustc", "protoc", "valgrind", "python3")],
                **timing(programs, 2 * len(programs)))


def programs():
    return {"old": (BASE, "native"), "new": (UPDATED, "native"), "peer": (UPDATED, "peer"),
            "old-wrapper": (BASE, "wrapper"), "new-wrapper": (UPDATED, "wrapper")}


def report(path):
    data = load(path)
    assert data["programs"] == {k: list(v) for k, v in programs().items()}
    assert len(data["blocks"]) == 2 * len(programs())
    print(BASE, "->", UPDATED, data["cpu"], data["versions"])
    print("Quota", data["quota"], "throttled µs", data["end"]["throttled_usec"] - data["start"]["throttled_usec"])
    print("Single-reader costs: instructions, requests and requested bytes per read, old/new/peer")
    for case in CASES:
        old, new, peer = (data["cost"][name][case] for name in ("old", "new", "peer"))
        assert min(old + new + peer) > 0
        assert new[1:] == old[1:]
        assert new[0] <= old[0] * (0.98 if case.startswith("one.") else 1.01)
        print(f"{case:14}", *(f"{ir/256:.1f},{n},{size}" for ir, n, size in (old, new, peer)))

    for workers in (1, 4):
        blocks = [pair[str(workers)] for pair in data["blocks"]]
        names = list(programs())[:3 if workers == 1 else 5]
        for i, block in enumerate(blocks):
            assert set(block) == set(names)
            for rows in block.values():
                assert list(rows) == (CASES if i < len(programs()) else CASES[::-1])
                for key, (n, cpu, elapsed, p50, p99) in rows.items():
                    assert n == workers * (1024 if key.startswith("words.") else 16384)
                    assert min(cpu, elapsed, p50) > 0 and p50 <= p99
        print(workers, "reader(s), median ns/read", "/".join(names))
        print("Input          CPU   elapsed   p50   p99   paired CPU and p99 vs old   peer CPU / new")
        for case in CASES:
            def row(column):
                def sample(r):
                    return r[column] / r[0] if column in (1, 2) else r[column]
                return "/".join(str(round(median(sample(b[name][case]) for b in blocks))) for name in names)

            def ratio(a, b, column):
                return median(p[a][case][column] / p[b][case][column] for p in blocks)

            print(f"{case:14}", *(row(col) for col in range(1, 5)),
                  *(f"{ratio('new', 'old', col) - 1:+.1%}" for col in (1, 4)),
                  f"{ratio('peer', 'new', 1):.3f}x")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--capture":
        os.chdir(sys.argv[2])
        save("mixed.json.gz", capture(programs()))
        report("mixed.json.gz")
    elif len(sys.argv) == 1:
        report(HERE / "mixed.json.gz")
    else:
        raise SystemExit("usage: results.py [--capture RUN_DIRECTORY]")
