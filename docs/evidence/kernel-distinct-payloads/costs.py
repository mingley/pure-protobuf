"""Capture and check inclusive Callgrind totals for eight copies and drops."""
from pathlib import Path
from runpy import run_path
import json
import sys

CASES = "unique256 unique1024 split1024 pairs1024 same1024 labels16".split()
ARMS = ("base", "fast")
ROOT = ("kernel_packed::record_window",)
ALLOC = {"__rust_alloc", "__rust_alloc_zeroed", "__rust_realloc", "__rust_dealloc"}


def capture(src, dest):
    frames_for = run_path(str(src / "frames.py"))["frames_for"]
    for arm in ARMS:
        data = {}
        for case in CASES:
            path = src / "extras" / arm / f"{case}-read.cg"
            stacks = frames_for(path)
            # Keep a compact stack trie. Parent indices refer to earlier entries.
            index = {(): -1}
            entries = []
            for stack in sorted(stacks):
                index[stack] = len(entries)
                entries.append([index[stack[:-1]], stack[-1], stacks[stack]])
            data[case] = entries
        (dest / f"{arm}.json").write_text(json.dumps(data, indent=1) + "\n")


def costs(entries, expected):
    stacks = []
    frames = {}
    for parent, label, n in entries:
        if not -1 <= parent < len(stacks) or type(n) is not int or n < 0:
            raise ValueError("invalid frame")
        stack = (() if parent == -1 else stacks[parent]) + (label,)
        if stack[:1] != ROOT or stack in frames:
            raise ValueError(stack)
        stacks.append(stack)
        frames[stack] = n
    total = frames[ROOT]
    if total != expected * 8:
        raise ValueError((total, expected))
    drop, = [n for k, n in frames.items() if len(k) == 2 and k[1].endswith("::drop_slow")]
    alloc = sum(n for k, n in frames.items() if k[-1].split("::")[-1] in ALLOC
                and not any(s.split("::")[-1] in ALLOC for s in k[:-1]))
    if not 0 < drop < total or not 0 < alloc < total:
        raise ValueError((total, drop, alloc))
    return [v / 8 for v in (total, drop, total - drop, alloc, total - alloc)]


def report(path):
    print("# Deep clone and drop instruction counts\n")
    print("Simulated instructions per copy, rounded. Drop includes frees.")
    print("The allocator columns repartition the same total across both phases.")
    print("They count the outer Rust allocation, reallocation and free calls, including callees.\n")
    print("| Input | Rust | Total | Arena drop | Other | Allocator | Outside allocator |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: |")
    data = {}
    for arm in ARMS:
        stats = [json.loads(row) for row in (path / f"{arm}.jsonl").read_text().splitlines()]
        expected = {r["case"]: r["instructions"] for r in stats if "instructions" in r}
        frames = json.loads((path / f"{arm}.json").read_text())
        if set(expected) != set(CASES) or set(frames) != set(CASES):
            raise ValueError("unexpected profile set")
        for name in CASES:
            data[arm, name] = costs(frames[name], expected[name])
    for name in CASES:
        for arm, label in zip(ARMS, ("Prior", "Now")):
            columns = " | ".join(f"{n:,.0f}" for n in data[arm, name])
            print(f"| {name} | {label} | {columns} |")


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--capture":
        src = Path(sys.argv[2])
        root = Path(sys.argv[3])
        root.mkdir(parents=True, exist_ok=True)
        for arm in ARMS:
            (root / f"{arm}.jsonl").write_bytes((src / "extras" / f"{arm}.jsonl").read_bytes())
        capture(src, root)
    elif len(sys.argv) <= 2:
        root = Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent / "profile"
    else:
        sys.exit("usage: costs.py [PROFILE | --capture BUILD PROFILE]")
    report(root)
