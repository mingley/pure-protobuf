"""Record in the scratch directory created by build.sh."""
from itertools import permutations
from pathlib import Path
from runpy import run_path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
shared = run_path(str(HERE.parent / "reflection-short-read/results.py"))
run = shared["run"]
ARMS = ("before", "after", "peer")


def measure(cpu, arm, index=False):
    prefix = f"./{arm}/" + ("index-" if index else "")
    symbol = ("index" if index else "json_names") + "::batch"
    args = ("google", "maps") if index else ("forward",)
    task = ("taskset", "-c", cpu)
    memory = run(*task, prefix + "metered", "alloc", *args).splitlines()
    values = {}
    with TemporaryDirectory(dir=".") as tmp:
        stem = Path(tmp) / "cost"
        rows = run(*task, "valgrind", "--tool=callgrind", "--quiet", "--compress-pos=no",
                   "--compress-strings=no", "--separate-callers=32", "--dump-before=" + symbol,
                   "--dump-after=" + symbol, "--callgrind-out-file=" + str(stem),
                   prefix + "clocked", "cost", *args).splitlines()
        for i, (row, alloc) in enumerate(zip(rows, memory, strict=True), 1):
            key, *counts = row.split()
            label, *sizes = alloc.split()
            assert label == key and counts == sizes[:-2] and key not in values
            dump = stem.with_suffix(f".{2*i}")
            text = dump.read_text()
            assert "desc: Trigger: --dump-after=" + symbol in text and "events: Ir" in text
            total, = (int(s.split()[1]) for s in text.splitlines() if s.startswith("summary: "))
            values[key] = [total, *map(int, sizes)]
            if key == "many" and cpu == "4":
                run("python3", "-B", "flame.py", str(dump))
                dump.with_suffix(".svg").replace(arm + ".svg")
    return values


def timed(cpu, command, *args):
    lines = run("taskset", "-c", cpu, command, "time", *args)
    return {k: list(map(int, v)) for k, *v in map(str.split, lines.splitlines())}


def capture(cpu):
    print("counters", cpu, flush=True)
    reads = {a: measure(cpu, a) for a in ARMS}
    lookup = {a: measure(cpu, a, True) for a in ARMS[:2]}
    start = shared["counters"]()
    blocks = []
    for step, order in enumerate(permutations(ARMS)):
        direction = "reverse" if step % 2 else "forward"
        print("timing", cpu, order, direction, flush=True)
        calls = {a: timed(cpu, f"./{a}/clocked", direction) for a in order}
        names = {a: timed(cpu, f"./{a}/index-clocked", "google", "maps")
                 for a in order if a != "peer"}
        blocks.append(dict(reads=calls, lookup=names))
    return dict(cpu=cpu, reads=reads, lookup=lookup, start=start, end=shared["counters"](),
                blocks=blocks)


if __name__ == "__main__":
    data = dict(
        sources=[(Path(a) / "source").read_text().strip() for a in ARMS[:2]],
        outcomes={a: dict(map(str.split, (Path(a) / "clocked.check").read_text().splitlines()))
                  for a in ARMS},
        inputs=shared["hash_files"](["probe/Cargo.lock", "probe/Cargo.toml", "probe/src/main.rs",
                                     "probe/src/meter.rs", "probe/examples/index.rs", "cases.txt",
                                     "google.fds", "grpc.fds", "legacy.fds"]),
        binaries=shared["hash_files"]([str(p) for a in ARMS for name in ("clocked", "metered")
                                       for p in sorted(Path(a).glob("*" + name))]),
        model=next(l.split(": ")[1] for l in Path("/proc/cpuinfo").read_text().splitlines()
                   if l.startswith("model name")),
        quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
        versions=[run(name, "--version") for name in ("rustc", "valgrind", "python3")])
    data["trials"] = [capture(cpu) for cpu in ("4", "3")]
    shared["save"]("data.json.gz", data)
