"""Capture in a scratch consumer directory. All source paths come from the checkout."""
import argparse
from pathlib import Path
from runpy import run_path
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
shared = run_path(str(HERE.parent / "reflection-short-read/results.py"))
run = shared["run"]
BASE = "c4f80cc23d9b12bcce4544ee972e0626a6f03dcd"
SCHEMAS = ("channelz", "grpc", "legacy", "google", "0", "1", "11", "12", "collision")
ARMS = ("before", "after")
MASKS = (("4", "1-4"), ("3", "0-3"))


def lookup_costs(side, schema):
    symbol = "index::batch"
    args = ("taskset", "-c", "4")
    alloc = run(*args, f"./{side}/metered", "alloc", schema, "maps").splitlines()
    costs = {}
    with TemporaryDirectory(dir=".") as tmp:
        stem = Path(tmp) / "cost"
        lines = run(*args, "valgrind", "--tool=callgrind", "--quiet", "--compress-pos=no",
                    "--compress-strings=no", "--separate-callers=32", "--dump-before=" + symbol,
                    "--dump-after=" + symbol, "--callgrind-out-file=" + str(stem),
                    f"./{side}/clocked", "cost", schema, "maps").splitlines()
        for i, (line, allocation) in enumerate(zip(lines, alloc, strict=True), 1):
            key, n = line.split()
            case, count, calls, size = allocation.split()
            assert (case, count) == (key, n) and key not in costs
            dump = stem.with_suffix(f".{2*i}")
            text = dump.read_text()
            assert "desc: Trigger: --dump-after=" + symbol in text and "events: Ir" in text
            ir, = [int(l.split()[1]) for l in text.splitlines() if l.startswith("summary: ")]
            costs[key] = [int(n), ir, int(calls), int(size)]
            if schema == "channelz" and key == "missing-name":
                run("python3", "-B", "index_flame.py", str(dump))
                dump.with_suffix(".svg").replace(Path(side) / "missing.svg")
    return costs


def capture(side):
    inputs = ["probe/examples/index.rs", "probe/Cargo.lock", "probe/src/main.rs",
              "probe/pbrs-0.2.4/src/dynamic.rs", "mix.fds", "one.bin", "scalar.bin", "nested.bin",
              "words.bin", *(s+".fds" for s in SCHEMAS[:4])]
    binaries = [side + sep + kind for sep in ("/", "-") for kind in ("clocked", "metered")]
    costs = {s: lookup_costs(side, s) for s in SCHEMAS}
    reads = shared["cost"](side, "native", side)
    data = dict(source=(Path(side) / "source").read_text().strip(),
                inputs=shared["hash_files"](inputs), binaries=shared["hash_files"](binaries),
                costs=costs, parses=reads)
    shared["save"](Path(side) / "costs.json.gz", data)


def timing():
    trials = []
    for single, four in MASKS:
        record = dict(cpus=[single, four], blocks=[], start=shared["counters"]())
        for step in range(8):
            order = ARMS if step % 4 in (0, 3) else ARMS[::-1]
            schemas = SCHEMAS if step % 2 == 0 else SCHEMAS[::-1]
            lookup = {}
            for s in schemas:
                lookup[s] = {}
                for side in order:
                    rows = run("taskset", "-c", single, f"./{side}/clocked", "time", s, "maps")
                    lookup[s][side] = {k: list(map(int, values)) for k, *values
                                       in map(str.split, rows.splitlines())}
            reads = {}
            for n, mask in ((1, single), (4, four)):
                reads[n] = {}
                for name in (*order, "peer") if step % 2 == 0 else ("peer", *order):
                    pin, arm = ("before", "peer") if name == "peer" else (name, "native")
                    lines = run("taskset", "-c", mask, f"./{pin}-clocked", "time", arm, str(n),
                                "reverse" if step % 2 else "forward")
                    reads[n][name] = {k: list(map(int, values)) for k, *values
                                      in map(str.split, lines.splitlines())}
            record["blocks"].append(dict(lookup=lookup, parses=reads))
            print("timed", single, four, step, flush=True)
        record["end"] = shared["counters"]()
        trials.append(record)
    shared["save"]("timing.json.gz", dict(
        cpu=next(l.split(": ")[1] for l in Path("/proc/cpuinfo").read_text().splitlines()
                 if l.startswith("model name")),
        quota=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
        versions=[run(name, "--version") for name in ("rustc", "protoc", "valgrind", "python3")],
        digests=shared["hash_files"]([s+"/costs.json.gz" for s in ARMS]),
        trials=trials, peer=shared["cost"]("before", "peer", "peer")))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("mode", choices=(*ARMS, "time"))
    mode = cli.parse_args().mode
    if mode == "time":
        timing()
    else:
        capture(mode)
