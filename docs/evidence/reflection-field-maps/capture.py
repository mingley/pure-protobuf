"""Measure file loads, field map copies and single-threaded public lookups on Linux."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from controls import PIN, shared

run = shared["run"]
FILES = ("channelz", "grpc", "legacy", "google")
INPUTS = (*FILES, "0", "1", "11", "12", "collision")
ARMS = ("maps", "flat")
CPUS = ("4", "3")


def arrays(text):
    return json.loads("[" + text.replace("] [", "], [") + "]")


def memory(cpu, schema):
    def invoke(*args):
        return run("taskset", "-c", cpu, *args).splitlines()

    pools = {}
    if schema in FILES:
        # Only compare the peer on the three descriptor sets it successfully loaded.
        for arm in (("file", "register") if schema == "google" else ("file", "register", "peer")):
            rows = invoke("./load", arm, schema + ".fds")
            inventory = {}
            for line in rows[:-2]:
                tag, name, ids = line.split(maxsplit=2)
                assert tag == "type" and name not in inventory
                inventory[name] = arrays(ids)
            first, again = (line.split() for line in rows[-2:])
            assert (first[0], again[0]) == ("pool", "repeat")
            pools[arm] = dict(fields=inventory, first=list(map(int, first[1:])),
                              repeat=list(map(int, again[1:])))
    layout = []
    for line in invoke("./metered", "layout", schema):
        kind, name, count, pair = line.split(maxsplit=3)
        layout.append([kind, name, int(count), *arrays(pair)])
    return dict(pools=pools, layout=layout)


def costs(schema, arm):
    alloc = run("taskset", "-c", "4", "./metered", "alloc", schema, arm).splitlines()
    symbol = "index::batch"
    result = {}
    with TemporaryDirectory(dir=".") as tmp:
        stem = Path(tmp) / "cost"
        rows = run("taskset", "-c", "4", "valgrind", "--tool=callgrind", "--quiet",
                   "--compress-pos=no", "--compress-strings=no", "--separate-callers=32",
                   "--dump-before=" + symbol, "--dump-after=" + symbol,
                   "--callgrind-out-file=" + str(stem), "./clocked", "cost", schema, arm).splitlines()
        for i, (line, allocation) in enumerate(zip(rows, alloc, strict=True), 1):
            case, count = line.split()
            a, n, requests, size = allocation.split()
            assert (case, count) == (a, n) and case not in result
            dump = stem.with_suffix(f".{2*i}")
            text = dump.read_text()
            assert "desc: Trigger: --dump-after=" + symbol in text and "events: Ir" in text
            ir, = [int(l.split()[1]) for l in text.splitlines() if l.startswith("summary: ")]
            result[case] = [int(count), ir, int(requests), int(size)]
            if (schema, case) == ("channelz", "json"):
                run("python3", "-B", "index_flame.py", str(dump))
                dump.with_suffix(".svg").replace(arm + ".svg")
    return result


def times(cpu, schema, arm):
    rows = run("taskset", "-c", cpu, "./clocked", "time", schema, arm).splitlines()
    return {name: list(map(int, values)) for name, *values in map(str.split, rows)}


def capture():
    flame = Path("flame.py").read_text().replace("reflection_screen::batch", "index::batch")
    flame = flame.replace("one packed ID, alternating 8 descriptors", "Channelz JSON name lookup")
    Path("index_flame.py").write_text(flame.replace("256 iterations", "4096 iterations"))
    files = ["clocked", "metered", "load", "probe/examples/index.rs", "probe/examples/load.rs",
             "probe/Cargo.lock", "controls.json.gz", *(s + ".fds" for s in FILES)]
    data = dict(source=PIN, sha256=shared["hash_files"](files), memory={}, costs={}, trials={})
    for schema in INPUTS:
        data["memory"][schema] = [memory(cpu, schema) for cpu in CPUS]
        data["costs"][schema] = {arm: costs(schema, arm) for arm in ARMS}
        print("cost", schema, flush=True)
    for cpu in CPUS:
        record = dict(start=shared["counters"](), blocks=[])
        for step in range(4):
            order = ARMS if step in (0, 3) else ARMS[::-1]
            inputs = INPUTS if step % 2 == 0 else INPUTS[::-1]
            record["blocks"].append({s: {a: times(cpu, s, a) for a in order} for s in inputs})
        record["end"] = shared["counters"]()
        data["trials"][cpu] = record
        print("time", cpu, flush=True)
    shared["save"]("measurements.json.gz", data)


if __name__ == "__main__":
    capture()
