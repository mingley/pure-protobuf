"""Compare each Rust arm against the same C samples and second baseline invocation."""
from collections import defaultdict
from pathlib import Path
from runpy import run_path
from statistics import median

HERE = Path(__file__).resolve().parent
study = run_path("docs/evidence/kernel-byte-payloads/table.py")
alloc = run_path("docs/evidence/kernel-distinct-payloads/allocator.py")


def datasets():
    for label in ("captures", "controls"):
        for op, suite, sizes, rows in study[label](HERE):
            for case in sizes:
                yield op, suite, case, label, [r for r in rows if r["case"] == case]
    rows = alloc["extra"](HERE)
    for case in alloc["sizes"]:
        yield "clone", "extras", case, "jemalloc", [r for r in rows if r["case"] == case]


def report():
    print("# Which improvements repeated?\n")
    print("CPU ratios above 1 favor the new Rust build. The last column counts")
    print("orders where the new build took less CPU than **both** earlier Rust launches.")
    print("Each row uses the same 24 launch orders on both builds.\n")
    print("| Case | Allocator | Build 1 old / new | Build 2 old / new | Old / repeat | Faster than both |")
    print("| --- | --- | ---: | ---: | ---: | ---: |")
    all_cases = defaultdict(list)
    for op, suite, case, label, rows in datasets():
        all_cases[op, suite, case].extend(rows)
        if op != "clone" or suite != "extras" or label == "controls":
            continue
        a, b = rows[:24], rows[24:]
        if len(a) != 24 or len(b) != 24:
            raise ValueError(case)
        hits = sum(r["fast"][0] < min(r["base"][0], r["again"][0]) for r in rows)
        control = median(r["base"][0]/r["again"][0] for r in rows)
        name = "glibc" if label == "captures" else label
        print(f"| {case} | {name} | {study['ratio'](a, 'base'):.3f}× | "
              f"{study['ratio'](b, 'base'):.3f}× | {control:.3f}× | {hits}/48 |")
    print("\n## Target coverage against the same C timings\n")
    print("All available orders must reach 1.5× C, including longer and allocator")
    print("checks. The two earlier columns run the same Rust executable.\n")
    print("| Operation | Earlier | Repeat | New |")
    print("| --- | ---: | ---: | ---: |")
    for op in ("parse", "clone"):
        groups = [rows for key, rows in all_cases.items() if key[0] == op]
        if len(groups) != 57:
            raise ValueError(op)
        counts = [sum(all(2*r["upb"][0] >= 3*r[k][0] for r in rows) for rows in groups)
                  for k in ("base", "again", "fast")]
        print(f"| {op} | " + " | ".join(f"{n}/57" for n in counts) + " |")

    print("\n## Which cases changed qualification?\n")
    print("A row appears when at least one Rust arm cleared every pair and another")
    print("missed. Fractions count pairs reaching 1.5× C. The last two columns")
    print("give median paired CPU ratios against the new Rust build.\n")
    print("| Operation | Input | Earlier | Repeat | New | Earlier / new | Repeat / new |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: |")
    for (op, suite, case), rows in all_cases.items():
        n = len(rows)
        counts = [sum(2*r["upb"][0] >= 3*r[k][0] for r in rows) for k in ("base", "again", "fast")]
        if min(counts) < n == max(counts):
            fractions = " | ".join(f"{v}/{n}" for v in counts)
            print(f"| {op} | {suite}/{case} | {fractions} | {study['ratio'](rows, 'base'):.3f}× | "
                  f"{study['ratio'](rows, 'again'):.3f}× |")


if __name__ == "__main__":
    report()
