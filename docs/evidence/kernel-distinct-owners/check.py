"""Validate complete clone/drop Callgrind traces and partition the self costs."""
from collections import Counter
import gzip
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
CASES = ("unique8", "unique256", "unique1024", "split1024", "pairs1024", "empty1024",
         "draw32", "long32", "b1024-8")
ALLOCATORS = ("glibc", "jemalloc")
ROOTS = {"rust": "kernel_packed::record_window", "upb": "record_window"}
N = 272


def group(stack):
    # stack starts at record_window. Pick only the outermost allocator call.
    # In particular upb's realloc(NULL, n) can call malloc internally.
    for fn in stack:
        if fn == "free":
            return "free"
        if fn in ("malloc", "calloc", "realloc"):
            return "alloc"
    if len(stack) == 1:
        return "wrapper"
    if stack[1] == "upb_Arena_Free" or stack[1].endswith("::drop_slow"):
        return "drop"
    if stack[1] in ("upb_Arena_Init", "upb_Message_DeepClone") or stack[1].endswith("::clone"):
        return "create"
    raise ValueError(f"unexpected child of record_window: {stack[1]}")


def costs(text, peer, allocator):
    root = ROOTS[peer]
    if ("ob=libjemalloc.so.2" in text) != (allocator == "jemalloc"):
        raise ValueError("allocator mapping mismatch")
    summary, = re.findall(r"^summary: (\d+)$", text, re.M)
    totals, = re.findall(r"^totals: (\d+)$", text, re.M)
    if "events: Ir\n" not in text or summary != totals or not int(summary):
        raise ValueError("incomplete instruction profile")
    counts = Counter()
    calls = 0
    stack = ()
    edge = False
    callee = None
    for line in text.splitlines():
        if line.startswith("fn="):
            path = line[3:].split("'")
            stack = path[:path.index(root) + 1][::-1] if root in path else ()
        elif line.startswith("cfn="):
            callee = line[4:].split("'")[0]
        elif line.startswith("calls="):
            if callee == root:
                calls += int(line[6:].split()[0])
            edge = True
        elif line[:1].isdigit():
            # The cost on an edge already appears in the callee's self costs.
            if not edge and stack:
                counts[group(stack)] += int(line.split()[1])
            edge = False
    if calls != N or sum(counts.values()) != int(summary):
        raise ValueError(f"unbalanced {peer} window: {calls} calls, {counts}, {summary}")
    if not all(counts[k] for k in ("create", "drop", "alloc", "free")):
        raise ValueError("missing clone phase")
    return counts


def report(root):
    for alloc in ALLOCATORS:
        print("##", alloc)
        print()
        print("| Case | Peer | Allocate | Free | Create | Drop | Caller | Total | Allocator share |")
        print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for case in CASES:
            for peer in ROOTS:
                path = root / f"{case}-{alloc}-{peer}.cg.gz"
                with gzip.open(path, "rt") as f:
                    c = costs(f.read(), peer, alloc)
                total = sum(c.values())
                fields = [c[k] for k in ("alloc", "free", "create", "drop", "wrapper")]
                values = " | ".join(f"{v/N:,.0f}" for v in fields + [total])
                print(f"| {case} | {peer} | {values} | {(c['alloc']+c['free'])/total:.2%} |")
        if alloc != ALLOCATORS[-1]:
            print()


if __name__ == "__main__":
    report(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "profiles")
