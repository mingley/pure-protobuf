"""Replay b50394a's saved deep clone and drop profiles and CPU pairs from the repo root."""
import json
from pathlib import Path
from runpy import run_path
from statistics import median

ARCHIVE = Path("docs/evidence/kernel-distinct-payloads")
PROFILE = ARCHIVE / "profile"
FRAMES = run_path(str(ARCHIVE / "costs.py"))
TIMING = run_path(str(ARCHIVE / "allocator.py"))
RUNS = {"unique256": 256, "unique1024": 1024, "pairs1024": 1024, "split1024": 896}
CONTROLS = ("b1-8", "b8-8", "s8-12", "s32-12", "b256-8", "b1024-8")


def partition(entries, stat):
    # The archive stores inclusive costs for eight calls. Validate its root,
    # trie and independent totals, then count each allocator subtree once.
    total, drop, _, alloc, outside = FRAMES["costs"](entries, stat["instructions"])
    left = [n for _, _, n in entries]
    paths = []
    payload = headers = release = free = 0
    for parent, label, n in entries:
        if parent >= 0:
            left[parent] -= n
        path = paths[parent] if parent >= 0 else ()
        paths.append((*path, label))
        if label.split("::")[-1] not in FRAMES["ALLOC"]:
            continue
        if any(s.split("::")[-1] in FRAMES["ALLOC"] for s in path):
            continue
        is_free = label.endswith("::__rust_dealloc")
        if path[1].endswith("::drop_slow") != is_free:
            raise ValueError("unexpected allocation phase")
        if is_free:
            free += n / 8
            if path[-1].endswith("::arena::ByteHeaders>>"):
                release += n / 8
        elif "pbrs::runtime::layout::clone_byte_run" in path:
            if "::fold::<" in path[-1]:
                payload += n / 8
            elif path[-1].endswith("::from_iter"):
                headers += n / 8
    if min(left) < 0 or not release or (stat["case"] in RUNS) != bool(payload and headers):
        raise ValueError("unexpected clone stack")
    parts = (payload, headers, alloc - free - payload - headers, release, free - release,
             drop - free, outside - (drop - free))
    if min(parts) < 0 or sum(parts) != total:
        raise ValueError("costs do not reconcile")
    return (*parts, total)


def stats(path):
    return {r["case"]: r for r in map(json.loads, path.read_text().splitlines())}


def instructions():
    stacks = json.loads((PROFILE / "fast.json").read_text())
    data = stats(PROFILE / "fast.jsonl")
    if set(stacks) != set(FRAMES["CASES"]):
        raise ValueError("unexpected cases")
    print("## Simulated instructions per deep clone and drop\n")
    print("| Input | Requests | Payload alloc | Header alloc | Other alloc | Buffer and header frees | Other frees | Rest of drop | Rest of operation | Total |")
    print("| --- |" + " ---: |" * 9)
    values = {}
    for name in FRAMES["CASES"]:
        row = data[name]
        expected = RUNS[name] + 8 if name in RUNS else 78
        if row["op"] != "clone" or row["requests"] != expected or row["frees"] != expected:
            raise ValueError(name)
        values[name] = partition(stacks[name], row)
        cells = " | ".join(f"{v:,.3f}" if v else "—" for v in values[name])
        print(f"| {name} | {expected:,} | {cells} |")
    print("\n## Simulated instructions per nonempty value\n")
    print("| Input | Payload alloc | Header alloc | Other alloc | Buffer and header frees | Other frees | Rest of drop | Rest of operation | Total |")
    print("| --- |" + " ---: |" * 8)
    a, b = "unique1024", "split1024"
    values["Difference"] = tuple(x - y for x, y in zip(values[a], values[b], strict=True))
    for name, count in {**RUNS, "Difference": RUNS[a] - RUNS[b]}.items():
        print(f"| {name} | " + " | ".join(f"{x/count:.3f}" for x in values[name]) + " |")
    print("\n## Short and cyclic controls\n")
    print("| Input | Requests | Frees | Total simulated instructions |")
    print("| --- | ---: | ---: | ---: |")
    first, repeat = (stats(ARCHIVE / build / "clone/bytes/fast.jsonl") for build in ("first", "repeat"))
    for name in CONTROLS:
        row = first[name]
        if row["op"] != "clone" or row != repeat[name]:
            raise ValueError(name)
        print(f"| {name} | {row['requests']:g} | {row['frees']:g} | {row['instructions']:,.3f} |")


def cpu():
    print("\n## CPU nanoseconds per deep clone and drop\n")
    print("| Input | Capture | Rust | C upb | C / Rust | C ÷ 1.5 | Median cut | ≥1.5× |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    study = TIMING["study"]
    for group, key in (("glibc", "captures"), ("glibc longer", "controls")):
        for op, suite, sizes, rows in study[key](ARCHIVE):
            if op == "clone" and suite in ("bytes", "extras"):
                for name in (CONTROLS if suite == "bytes" else sizes):
                    if name in sizes:
                        timing_row(name, group, rows)
    rows = TIMING["extra"](ARCHIVE)
    for name in TIMING["sizes"]:
        timing_row(name, "jemalloc", rows)


def timing_row(name, group, rows):
    cases = [r for r in rows if r["case"] == name]
    rust, peer = (median(r[k][0] / (256 * r["n"]) for r in cases) for k in ("fast", "upb"))
    ratio = median(r["upb"][0] / r["fast"][0] for r in cases)
    hits = sum(2 * r["upb"][0] >= 3 * r["fast"][0] for r in cases)
    print(f"| {name} | {group} | {rust:,.1f} | {peer:,.1f} | {ratio:.3f}× "
          f"| {peer / 1.5:,.1f} | {max(0, 1 - ratio / 1.5):.1%} | {hits}/{len(cases)} |")


if __name__ == "__main__":
    instructions()
    cpu()
