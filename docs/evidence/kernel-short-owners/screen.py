"""Matched comparisons, including the original kernel-bench fixture contents."""
import argparse
import csv
import hashlib
import os
from pathlib import Path
import random
import runpy
import subprocess

ROLES = ("base", "repeat", "compact", "upb")
STAGES = ("parse", "edit", "clone", "drop_source", "reclone", "drop_first", "clear", "drop")
METRICS = ("calls", "requested", "live", "usable", "peak", "peak_usable")


def fixtures(driver):
    cases = {name: (values, labels, single) for name, values, labels, single in driver["cases"]()}
    for case in ("empty", "unique1", "unique8", "unique1024", "pairs1024", "same1024",
                 "empty1024", "split1024", "varied1024", "long32", "draw32", "labels16"):
        yield case, *cases[case]
    yield "cyclic1024", cases["unique8"][0] * 128, [], b""
    labels = []
    for i in range(1024):
        width = 128 if i == 511 else i % 18
        prefix = "λ".encode() if width >= 2 else b""
        labels.append(prefix + bytes([97 + i % 26]) * (width - len(prefix)))
    yield "utf8_varied", [], labels, b""


def before_edit(items, stride, labels):
    # Invert selected payloads *before* the edit. Restoring those positions
    # means every clone sees exactly the original payloads, including pairs.
    def change(value):
        if not labels:
            return bytes(b ^ 0x5A for b in value)
        text = value.decode()
        return "".join("μ" if c == "λ" else chr(ord(c) ^ 1) for c in text).encode()
    return [change(v) if stride and i % stride == 0 else v for i, v in enumerate(items)]


def prepare(driver):
    result = {}
    for name, values, labels, single in fixtures(driver):
        count = len(values) + len(labels)
        n, _ = driver["prepare"](name, values, labels, single)
        expected = name + ".canonical"
        assert Path(expected).stat().st_size < 65536
        modes = {"none": 0}
        if count > 1:
            modes.update(first=count, half=2)
        if count:
            modes.update(all=1)
        for mode, stride in modes.items():
            case = name + "-" + mode
            initial = before_edit(values, stride, False)
            text = before_edit(labels, stride, True)
            batch, _ = driver["prepare"](case, initial, text, single)
            assert batch == n
            result[name, mode] = [case, case + ".canonical", expected, str(stride), str(n)]
    return result


def schedule(inputs):
    for name, mode in inputs:
        if mode == "none":
            yield name, mode, "parse"
        if mode == "half" or (name, "half") not in inputs:
            if mode != "none":
                yield name, mode, "edit"
            yield name, mode, "clone"
            yield name, mode, "reclone"
        elif name in {"unique8", "unique1024", "varied1024", "long32", "utf8_varied"}:
            yield name, mode, "clone"


def invoke(role, args, op, env):
    binary = "base" if role == "repeat" else role
    if op == "heap":
        binary += "-heap"
    # Equal argv[0] for all peers to avoid changing allocator size classes.
    output = subprocess.check_output(["owners", op, *args], executable="./" + binary,
                                     env=env, text=True)
    return [list(map(int, row.split())) for row in output.splitlines()]


def trace(inputs, allocators):
    with open("heap.csv", "x") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["allocator", "case", "mode", "role", "stage", *METRICS])
        for allocator, env in allocators:
            for (name, mode), args in inputs.items():
                for role in ROLES:
                    rows = invoke(role, args, "heap", env)
                    for stage, values in zip(STAGES, rows, strict=True):
                        assert len(values) == len(METRICS)
                        calls, requested, live, usable, peak, peak_usable = values
                        assert live <= peak <= requested and live <= usable <= peak_usable
                        if role == "upb" and stage == "drop":
                            assert live == usable == 0
                        writer.writerow([allocator, name, mode, role, stage, *values])


def measure(inputs, driver, allocators):
    rng = random.Random(907)
    with open("timing.csv", "x") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["allocator", "case", "mode", "operation", "block", "order",
                         "role", "batch", "cpu_ns", "batch_p50_ns", "batch_p99_ns"])
        for allocator, env in allocators:
            for name, mode, op in schedule(inputs):
                args = inputs[name, mode]
                for block, order in enumerate(driver["orders"](list(ROLES), rng)):
                    for role in order:
                        (row,) = invoke(role, args, op, env)
                        cpu, p50, p99 = row
                        assert cpu > 0 and p99 >= p50 > 0
                        writer.writerow([allocator, name, mode, op, block, "/".join(order),
                                         role, args[-1], *row])
                stream.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    what = parser.add_mutually_exclusive_group()
    what.add_argument("--check", action="store_true")
    what.add_argument("--heap", action="store_true")
    what.add_argument("--timing", action="store_true")
    opts = parser.parse_args()
    os.chdir(opts.out)
    driver = runpy.run_path("source/bench/kernel/compare.py")
    inputs = prepare(driver)
    env = os.environ.copy()
    env.pop("LD_PRELOAD", None)
    env.pop("MALLOC_CONF", None)
    if opts.check:
        for args in inputs.values():
            for role in ("base", "compact", "upb"):
                assert invoke(role, args, "check", env) == []
        print(f"Validated {len(inputs)} inputs against both Rust builds and FASTTABLE")
        return
    jemalloc = Path(os.environ.get("JEMALLOC", "/usr/lib/x86_64-linux-gnu/libjemalloc.so.2"))
    jemalloc = jemalloc.resolve(strict=True)
    allocators = [("glibc", env), ("jemalloc", dict(env, LD_PRELOAD=str(jemalloc)))]
    digest = hashlib.sha256(jemalloc.read_bytes()).hexdigest()
    Path("allocator.txt").write_text(f"{digest}  {jemalloc}\n")
    if not opts.timing:
        trace(inputs, allocators)
    if not opts.heap:
        measure(inputs, driver, allocators)


if __name__ == "__main__":
    main()
