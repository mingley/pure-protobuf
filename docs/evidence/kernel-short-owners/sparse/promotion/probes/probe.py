"""Cluster, spread and remote disposal controls for the third arm."""
import argparse
import csv
import hashlib
import os
from pathlib import Path
import random
import runpy
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
import screen

CASES = {"unique8": 8, "unique1024": 1024, "varied1024": 1024, "labels16": 1024}
DENSE = {"unique1024", "labels16"}
ALLOCATORS = ("glibc", "jemalloc")


def positions(case):
    n = CASES[case]
    mid = n // 2
    yield "repeat2", (mid, mid)
    yield "front2", (0, 1)
    yield "middle2", (mid, mid + 1)
    yield "middle3", (mid, mid + 1, mid + 2)
    yield "tail3", (n - 3, n - 2, n - 1)
    yield "spread3", (0, mid, n - 1)
    if case in DENSE:
        yield "adjacent_half", range(mid)
        yield "spread_half", range(0, n, 2)
        yield "all", range(n)


def schedule():
    for case in CASES:
        for mode, indices in positions(case):
            if mode != "all":
                for op in ("edit", "clone"):
                    yield case, mode, op, len(indices)
            if mode in ("middle2", "middle3", "spread_half", "all"):
                for op in ("local", "remote"):
                    yield case, mode, op, len(indices)


def prepare(driver):
    cases = {case: (values, labels, single)
             for case, values, labels, single in driver["cases"]()}
    inputs = {}
    for case, n in CASES.items():
        values, labels, single = cases[case]
        assert not single and bool(values) != bool(labels)
        items = values or labels
        assert len(items) == n
        batch, _ = driver["prepare"](case, values, labels, single)
        changed = screen.before_edit(items, 1, bool(labels))
        for mode, indices in positions(case):
            start = items.copy()
            for i in indices:
                start[i] = changed[i]
            assert sum(a != b for a, b in zip(start, items, strict=True)) == len(set(indices))
            name = case + "-" + mode
            size, _ = driver["prepare"](name, start if values else [], start if labels else [], single)
            assert size == batch
            inputs[case, mode] = [name, name + ".canonical", case + ".canonical",
                                  ",".join(map(str, indices)), str(batch)]
    return inputs


def measure(inputs, driver, allocators):
    rng = random.Random(319)
    with open("samples.csv", "x") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["allocator", "case", "mode", "operation", "writes", "block",
                         "order", "role", "batch", "iterations", "cpu_ns",
                         "batch_p50_ns", "batch_p99_ns"])
        for kind, env in allocators:
            for case, mode, op, writes in schedule():
                args = inputs[case, mode].copy()
                iterations = 256
                if op in {"local", "remote"}:
                    args[-1] = "8"
                    iterations = 128
                for block, order in enumerate(driver["orders"](list(screen.ROLES), rng)):
                    for role in order:
                        (row,) = screen.invoke(role, args, op, env)
                        cpu, p50, p99 = row
                        assert cpu > 0 and p99 >= p50 > 0
                        writer.writerow([kind, case, mode, op, writes, block, "/".join(order),
                                         role, args[-1], iterations, *row])
                stream.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    what = parser.add_mutually_exclusive_group(required=True)
    what.add_argument("--check", action="store_true")
    what.add_argument("--timing", action="store_true")
    opts = parser.parse_args()
    out = opts.out.resolve(strict=True)
    driver = runpy.run_path(str(out / "source/bench/kernel/compare.py"))
    os.chdir(out / "probes")
    inputs = prepare(driver)
    env = os.environ.copy()
    env.pop("LD_PRELOAD", None)
    env.pop("MALLOC_CONF", None)
    jemalloc = Path(os.environ.get("JEMALLOC", "/usr/lib/x86_64-linux-gnu/libjemalloc.so.2"))
    jemalloc = jemalloc.resolve(strict=True)
    digest = hashlib.sha256(jemalloc.read_bytes()).hexdigest()
    allocators = [("glibc", env), ("jemalloc", dict(env, LD_PRELOAD=str(jemalloc)))]
    manifest = f"{digest}  {jemalloc}\n"
    if opts.check:
        for kind, allocator in allocators:
            for args in inputs.values():
                for role in ("base", "compact", "upb"):
                    assert screen.invoke(role, args, "check", allocator) == []
            print(f"{kind} verified {len(inputs)} detached transfers in both Rust builds and C")
        Path("allocator.txt").write_text(manifest)
        return
    assert Path("allocator.txt").read_text() == manifest
    measure(inputs, driver, allocators)


if __name__ == "__main__":
    main()
