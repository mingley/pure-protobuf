"""One, two and three replacements on the existing owner binaries."""
import argparse
from collections import defaultdict
import hashlib
import os
from pathlib import Path
import runpy
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import report
import screen

CASES = ("unique8", "unique1024", "varied1024", "labels16", "long32")
MODES = ("one", "two", "three")
ALLOCATORS = ("glibc", "jemalloc")


def prepare(driver):
    fixtures = {name: (values, labels, single)
                for name, values, labels, single in driver["cases"]()}
    inputs = {}
    for name in CASES:
        values, labels, single = fixtures[name]
        count = len(values) + len(labels)
        assert bool(values) != bool(labels) and not single
        n, _ = driver["prepare"](name, values, labels, single)
        for k, mode in enumerate(MODES, 1):
            stride = (count + k - 1) // k
            assert len(range(0, count, stride)) == k
            case = name + "-" + mode
            initial = screen.before_edit(values, stride, False)
            text = screen.before_edit(labels, stride, True)
            assert sum(a != b for a, b in zip(initial + text, values + labels, strict=True)) == k
            batch, _ = driver["prepare"](case, initial, text, single)
            assert batch == n
            inputs[name, mode] = [case, case + ".canonical", name + ".canonical",
                                  str(stride), str(batch)]
    return inputs


def tables(root):
    # The parent validator requires exactly 51 inputs. Validate this independent
    # 15-input schedule here and reuse its printers for matching units.
    inputs = [(case, mode) for case in CASES for mode in MODES]
    heap = defaultdict(dict)
    for row in report.rows(root, "heap"):
        key = row["allocator"], row["case"], row["mode"]
        slot = row["role"], row["stage"]
        assert slot not in heap[key]
        heap[key][slot] = {k: int(row[k]) for k in screen.METRICS}
    assert set(heap) == {(a, *pair) for a in ALLOCATORS for pair in inputs}
    for group in heap.values():
        assert len(group) == len(screen.ROLES) * len(screen.STAGES)
        for role in screen.ROLES:
            prev = {k: 0 for k in screen.METRICS}
            for stage in screen.STAGES:
                data = group[role, stage]
                assert all(data[k] >= prev[k] for k in ("calls", "requested", "peak", "peak_usable"))
                assert data["live"] <= data["peak"] <= data["requested"]
                assert data["live"] <= data["usable"] <= data["peak_usable"]
                if role == "repeat":
                    base = group["base", stage]
                    assert all(data[k] == base[k] for k in ("calls", "requested", "peak", "live"))
                prev = data
        assert group["upb", "drop"]["live"] == group["upb", "drop"]["usable"] == 0

    timings = defaultdict(dict)
    for row in report.rows(root, "timing"):
        key = row["allocator"], row["case"], row["mode"], row["operation"]
        order = row["order"].split("/")
        assert sorted(order) == sorted(screen.ROLES)
        block = timings[key].setdefault(int(row["block"]), {})
        role = row["role"]
        assert order == list(block) + order[len(block):]
        assert role == order[len(block)]
        assert int(row["batch_p99_ns"]) >= int(row["batch_p50_ns"]) > 0
        batch = int(row["batch"])
        assert batch > 0
        block[role] = int(row["cpu_ns"]) / (256 * batch)
        assert block[role] > 0
    assert set(timings) == {(a, *op) for a in ALLOCATORS for op in screen.schedule(inputs)}
    for blocks in timings.values():
        assert sorted(blocks) == list(range(8))
        for role in screen.ROLES:
            assert sorted(list(row).index(role) for row in blocks.values()) == [0, 0, 1, 1, 2, 2, 3, 3]
    print("# One, two and three replacements\n")
    for allocator in ALLOCATORS:
        report.cpu_table(timings, allocator)
        report.heap_table(heap, allocator)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    what = parser.add_mutually_exclusive_group(required=True)
    for option in ("--check", "--heap", "--timing", "--report"):
        what.add_argument(option, action="store_true")
    opts = parser.parse_args()
    out = opts.out.resolve(strict=True)
    root = out / "controls"
    if opts.report:
        tables(root)
        return

    driver = runpy.run_path(str(out / "source/bench/kernel/compare.py"))
    root.mkdir(exist_ok=True)
    os.chdir(root)
    for name in ("table", "base", "compact", "upb", "base-heap", "compact-heap", "upb-heap"):
        path = Path(name)
        if not path.exists():
            path.symlink_to(Path("..") / name)
        assert path.samefile(out / name)
    inputs = prepare(driver)
    env = os.environ.copy()
    env.pop("LD_PRELOAD", None)
    env.pop("MALLOC_CONF", None)
    if opts.check:
        for args in inputs.values():
            for role in ("base", "compact", "upb"):
                assert screen.invoke(role, args, "check", env) == []
        print(f"Validated {len(inputs)} controls against both Rust builds and FASTTABLE")
        return
    jemalloc = Path(os.environ.get("JEMALLOC", "/usr/lib/x86_64-linux-gnu/libjemalloc.so.2"))
    jemalloc = jemalloc.resolve(strict=True)
    digest = hashlib.sha256(jemalloc.read_bytes()).hexdigest()
    assert (out / "allocator.txt").read_text() == f"{digest}  {jemalloc}\n"
    allocators = [("glibc", env), ("jemalloc", dict(env, LD_PRELOAD=str(jemalloc)))]
    if opts.heap:
        screen.trace(inputs, allocators)
    elif opts.timing:
        screen.measure(inputs, driver, allocators)


if __name__ == "__main__":
    main()
