"""Compare instruction counts at N and 2N loads to remove process setup."""
from pathlib import Path
import json
import subprocess
import sys

# Schema, expected message, warm hit iterations and fresh construction iterations.
SCHEMAS = {
    "person": ("example.Person", 20000, 500),
    "nested": ("json_nested.Parent", 5000, 128),
    "lean": ("google.protobuf.FileDescriptorSet", 1000, 24),
    "descriptor": ("google.protobuf.FileDescriptorSet", 128, 6),
}
MODES = ("hit", "collision", "cold", "peer", "peer-cold")


def command(label, binary, schema, mode, count):
    return [f"./{label}.{binary}", f"{schema}.fds", SCHEMAS[schema][0], mode, str(count)]


def instructions(label, schema, mode):
    trace = schema == "lean" and mode == "hit"
    opts = ["--compress-pos=no", "--compress-strings=no", "--separate-callers=12"] if trace else []
    n = 128 if mode == "hit" else 2
    totals = []
    for count in (n, 2 * n):
        file = Path(label + ".cg" if trace and count == 2 * n else "sample.cg")
        subprocess.run(["valgrind", "--quiet", "--tool=callgrind", *opts,
                        "--callgrind-out-file=" + str(file),
                        *command(label, "cpu", schema, mode, count)],
                       check=True, stdout=subprocess.DEVNULL)
        line, = (s for s in file.read_text().splitlines() if s.startswith("summary:"))
        totals.append(int(line.split()[1]))
    return [n, *totals]


if __name__ == "__main__":
    label, = sys.argv[1:]
    results = []
    for schema in SCHEMAS:
        for mode in MODES:
            alloc = subprocess.check_output(command(label, "alloc", schema, mode, 1))
            costs = instructions(label, schema, mode) if mode in ("hit", "collision") else None
            results.append([schema, mode, costs, *map(int, alloc.split(b","))])
    with Path(label + ".json").open("x") as f:
        json.dump(results, f)
        f.write("\n")
