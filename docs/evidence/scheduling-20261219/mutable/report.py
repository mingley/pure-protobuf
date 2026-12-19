"""Check generated-kernel measurements and print paired per-case medians."""
import argparse
from collections import defaultdict
from pathlib import Path
from runpy import run_path


def report(root, replacements, joint, candidate):
    def source(name):
        plain = root / (name + ".csv")
        return plain if plain.exists() else root / (name + ".csv.gz")

    driver = run_path("bench/kernel/compare.py")
    tables = run_path("bench/tables.py")
    check = tables["check"]
    if replacements:
        arms = ["current", "drop-test", "static", "copy"]
        operations = ["edit-0", "edit-1", "edit-8", "edit-128"]
        cases = ("unique1", "unique8", "unique1024", "varied1024")
        expected = {(case, op) for op in operations for case in cases}
    else:
        arms = (["current", "edit"] if joint else ["current"]) + ["upb-fast", "upb", "google"]
        operations = ["parse_edit", "parse_tree"]
        expected = {(case[0], "parse_edit") for case in driver["cases"]()
                    if "parse_edit" in driver["batch_operations"](case)}
        expected.update((case, op) for case, op, *_ in driver["record_inputs"]() if op == "parse_tree")
    check(candidate in arms, f"{candidate} missing from this comparison")
    peers = [role for role in arms if role != candidate]
    roles = {"base", *arms}
    blocks = set(range(2 * len(roles)))
    samples = defaultdict(lambda: defaultdict(dict))
    loads, orders = {}, {}
    for row in tables["read"](source("raw")):
        key = row["case"], row["operation"]
        block, role = int(row["block"]), row["role"]
        n = int(row["batch"])
        check(n == loads.setdefault(key, n) > 0 and int(row["cpu_ns"]) > 0, f"bad sample {key}")
        check(0 < int(row["batch_p50_ns"]) <= int(row["batch_p99_ns"]), f"batch latency {key}")
        order = row["order"].split("/")
        check(order == orders.setdefault((key, block), order), f"inconsistent order {key}")
        tables["add"](samples, key, block, role, int(row["cpu_ns"]) / (256 * n))
    tables["complete"](samples, expected, blocks, roles)
    counts = {}
    for row in tables["read"](source("alloc")):
        key = row["case"], row["operation"]
        role = row["role"]
        n = int(row["batch"])
        check(n == loads[key] and (key, role) not in counts, f"bad allocation count {key}")
        counts[key, role] = tuple(int(row[k]) / n for k in ("calls", "requested_bytes"))
        check(all(x >= 0 for x in counts[key, role]), f"negative allocation count {key}")
    check(set(counts) == {(key, role) for key in expected for role in roles - {"google"}}, "allocation roles")
    for key in expected:
        plan = [orders[key, block] for block in sorted(blocks)]
        check(all(list(samples[key][b]) == orders[key, b] for b in blocks), f"row order {key}")
        check(all(sorted(pos) == sorted(list(roles) * 2) for pos in zip(*plan, strict=True)), f"unbalanced {key}")

    def rows(data):
        for row in tables["case_rows"](data, candidate, "base", peers):
            key = tuple(row[:2])
            totals = zip(counts[key, "base"], counts[key, candidate], strict=True)
            changes = [f"{a:g} → {b:g}" for a, b in totals]
            yield [row[0], *row[2:6 + 2 * len(peers)], *changes]

    for op in operations:
        print(f"\n### {op}\n")
        data = {k: d for k, d in samples.items() if k[1] == op}
        tables["table"](["Case", "Before", candidate, *peers, "Wins", "vs Before",
                         *(f"vs {p}" for p in peers), "Allocations", "Requested bytes"], rows(data))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--candidate", choices=("current", "edit", "drop-test"), default="current")
    kind = parser.add_mutually_exclusive_group()
    kind.add_argument("--joint", action="store_true")
    kind.add_argument("--replacements", action="store_true")
    args = parser.parse_args()
    report(args.directory, args.replacements, args.joint, args.candidate)
