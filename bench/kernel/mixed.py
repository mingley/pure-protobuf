"""Mix forwarding with full changes of one message type.

Usage: mixed.py OUT.csv ROLE=RECORDS_BINARY...
"""

import csv
import random
import subprocess
import sys

from compare import orders, record_inputs


def operations():
    for threads in (1, 4):
        for order in ("even", "random"):
            for percent in (10, 25, 33, 50, 66, 90):
                yield f"mix-{order}-{percent}-{threads}"
        yield f"mix-burst-50-{threads}"


def main(out, *binaries):
    roles = dict(binary.split("=", 1) for binary in binaries)
    rng = random.Random(7164)
    with open(out, "x") as file:
        rows = csv.writer(file, lineterminator="\n")
        rows.writerow(["case", "operation", "block", "order", "role", "batch", "cpu_ns"])
        for name, base, _, (schema, _, path, _) in record_inputs():
            if base != "parse" or not name.endswith("typical") or schema == "gm1_proto3":
                continue
            n = max(8, min(256, 32768 // len(open(path, "rb").read())))
            for op in operations():
                cpus = "0-3" if op.endswith("-4") else "2"
                for block, order in enumerate(orders(list(roles), rng)):
                    for role in order:
                        args = ["taskset", "-c", cpus, roles[role], schema, op, path, str(n)]
                        cpu = subprocess.check_output(args).split()[0].decode()
                        rows.writerow([name, op, block, "/".join(order), role, n, cpu])


if __name__ == "__main__":
    main(*sys.argv[1:])
