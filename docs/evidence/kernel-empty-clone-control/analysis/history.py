"""Read saved clone measurements from the repository root. No benchmark runs."""
import json
from pathlib import Path
from runpy import run_path
from statistics import median, quantiles

E = Path("docs/evidence")
ALLOC = run_path(str(E / "kernel-distinct-payloads/allocator.py"))
STUDY = ALLOC["study"]
CASES = {"bytes": "b1024-0", "extras": "empty1024"}
ARCHIVES = ("independent-bytes", "split-values", "distinct-payloads",
            "payload-lifetime", "dictionary-clones")
CURRENT = E / "kernel-dictionary-clones"


def check_wire():
    control = run_path(str(E / "kernel-byte-payloads/controls.py"))
    fixtures = run_path(str(E / "kernel-byte-headers/fixtures.py"))
    fields = dict(fixtures["cases"]())
    extra, = [control["wire"](field, v) for name, _, field, v in control["messages"]()
              if name == CASES["extras"]]
    if not fields[CASES["bytes"]] == extra == b"\x0a\x00" * 1024:
        raise ValueError("expected the same 1,024 empty fields")


def profile(folder, arm):
    for suite, name in CASES.items():
        rows = (folder / suite / f"{arm}.heap").read_text().splitlines()
        values, = [line.split()[8:] for line in rows if line.split()[0] == name]
        if list(map(int, values)) != [6, 16715, 16715, 16768, 16715, 16768, 16715]:
            raise ValueError((folder, name, arm))
    stats = (folder / "bytes" / f"{arm}.jsonl").read_text().splitlines()
    row, = [r for r in map(json.loads, stats) if r["case"] == CASES["bytes"]]
    if (row["op"], row["requests"], row["frees"], row["bytes"]) != ("clone", 6, 6, 16715):
        raise ValueError((folder, arm))
    return row["instructions"]


def by_build(rows, name):
    data = [r for r in rows if r["case"] == name]
    if len(data) != 48:
        raise ValueError(name)
    return data[:24], data[24:]


def detail(label, name, rows):
    if len(rows) != 24:
        raise ValueError(name)
    ns = [median(r[k][0] / (256 * r["n"]) for r in rows) for k in ("base", "again", "fast", "upb")]
    a, b, c, d = ns
    q1, mid, q3 = quantiles([r["base"][0] / r["fast"][0] for r in rows], n=4, method="inclusive")
    pair = [(r["base"][0], r["again"][0], r["fast"][0]) for r in rows]
    gap = median(2 * abs(x - y) / (x + y) for x, y, _ in pair)
    slower = sum(z > max(x, y) for x, y, z in pair)
    ratio = STUDY["ratio"]
    print(f"| {name} | {label} | {a:.1f} / {b:.1f} / {c:.1f} | {mid:.3f} [{q1:.3f}–{q3:.3f}] "
          f"| {ratio(rows, 'again'):.3f} | {gap:.1%} | {slower}/24 "
          f"| {ratio(rows, 'base', 1):.3f} | {d:,.1f} | {ratio(rows, 'upb'):.2f} |")


def report():
    check_wire()
    data = {(op, suite): rows for op, suite, _, rows in STUDY["captures"](CURRENT)}
    longer = {(op, suite): rows for op, suite, _, rows in STUDY["controls"](CURRENT)}
    print("# Archived results for 1,024 empty byte strings\n")
    print("[Method and interpretation](README.md) · [Raw comparison](../../kernel-dictionary-clones/README.md)\n")
    print("| Input | Run | CPU ns old / rerun / new | Old / new [Q1–Q3] | Rerun / new | Rerun gap | New slower than both | Batch wall p50 old / new | C ns | C / new |")
    print("| --- | --- |" + " ---: |" * 8)
    for suite, name in CASES.items():
        for i, rows in enumerate(by_build(data["clone", suite], name), 1):
            detail(f"Build {i}", name, rows)
        detail("Build 2 longer", name, [r for r in longer["clone", suite] if r["case"] == name])
    for i, rows in enumerate(by_build(ALLOC["extra"](CURRENT), "empty1024"), 1):
        detail(f"Build {i} jemalloc", "empty1024", rows)

    print("\n## Other controls on glibc, paired CPU ratios\n")
    print("| Operation | Input | Build 1 old / new | Build 1 rerun / new | Build 2 old / new | Build 2 rerun / new |")
    print("| --- | --- |" + " ---: |" * 4)
    for op, suite, names in (("parse", "bytes", "b1024-0"), ("parse", "extras", "empty1024"),
                             ("clone", "bytes", "b1-0 b16-0 b1024-8"),
                             ("clone", "extras", "split1024 unique1024 draw32")):
        for name in names.split():
            ratios = [STUDY["ratio"](g, arm) for g in by_build(data[op, suite], name)
                      for arm in ("base", "again")]
            print(f"| {op} | {name} | " + " | ".join(f"{x:.3f}" for x in ratios) + " |")

    print("\n## Clone history on glibc, paired old / new CPU by build\n")
    print("| Comparison | b1024-0 Ir old → new | b1024-0 build 1 | Build 2 | empty1024 build 1 | Build 2 |")
    print("| --- |" + " ---: |" * 5)
    peers, binaries = set(), set()
    for study in ARCHIVES:
        folder = E / f"kernel-{study}"
        before, after = [line.split("=")[1][:7] for line in (folder / "replay.sh").read_text().splitlines()
                         if line.startswith(("before=", "after="))]
        profiles = []
        for phase in ("first", "repeat"):
            root = folder / phase / "clone"
            pins = {k: v for v, k in map(str.split, (root / "pins.sha256").read_text().splitlines())}
            peers.add((pins["peer"], pins["bytes/desc"]))
            binaries.update([pins["bytes/base/time"], pins["bytes/fast/time"]])
            profiles.append([profile(root, arm) for arm in ("base", "fast")])
        if profiles[0] != profiles[1]:
            raise ValueError(study)
        runs = {s: rows for op, s, _, rows in STUDY["captures"](folder) if op == "clone"}
        ratios = [STUDY["ratio"](g, "base") for suite, name in CASES.items()
                  for g in by_build(runs[suite], name)]
        ir = " → ".join(f"{x:,.0f}" for x in profiles[0])
        print(f"| [{before} → {after}](../../{folder.name}/README.md) | {ir} | "
              + " | ".join(f"{x:.3f}" for x in ratios) + " |")
    if len(peers) != 1 or len(binaries) != 4 * len(ARCHIVES):
        raise ValueError("changed peer or repeated Rust binary digest")


if __name__ == "__main__":
    report()
