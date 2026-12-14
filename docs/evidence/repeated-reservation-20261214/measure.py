"""Record public generated parser costs in a field or mirror build directory."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-field-group-20261214"))
import collect

collect.BASE = "9b8f7b734387e6934561d4e293a862382a5c888a"
from report import load

LINKS = ("field", "mirror")
KINDS = ("string", "bytes")
CORE = [f"share{k}after{n}" for k in KINDS for n in (2, 4, 32)]
CONTROL = [f"share{k}only{n}" for k in KINDS for n in (2, 32, 33, 256)]
CONTROL += [f"share{k}after1" for k in KINDS]
MORE = [f"{owner}{k}{side}{n}" for k in KINDS for n in (2, 4, 32)
        for owner in ("share", "slice") for side in ("before", "after", "varyafter")]
PROFILES = [(c, "parse") for c in CORE + CONTROL]
PROFILES += [(c, op) for c in CORE if not c.endswith("4") for op in ("read", "write")]
PROFILES += [(f"share{k}varyafter{n}", "parse") for k in KINDS for n in (2, 4, 32)]
ALLOC = [(c, "parse") for c in MORE if (c, "parse") not in PROFILES]
TIMED = PROFILES + [(f"slice{k}after{n}", "read") for k in KINDS for n in (2, 32)]
TIMED += [(f"share{k}before{n}", "parse") for k in KINDS for n in (2, 4, 32)]


def keys(cells):
    return [f"{c}/{peer}/{op}" for c, op in cells for peer in collect.PEERS]


def allocations(name):
    counts = []
    for n in (500, 1000):
        row = collect.output(["./field.alloc", *collect.args(name), str(n)]).split(",")
        counts.append(list(map(int, row[2:])))
    return name, counts


def capture():
    with ThreadPoolExecutor(max_workers=2) as pool:
        profiles = dict(pool.map(collect.profile, keys(PROFILES)))
        extra = dict(pool.map(allocations, keys(ALLOC)))
    collect.save("work", rows=profiles, extra=extra, sha256=collect.hashes_at())


def check(folder):
    data = load(folder / "work.json.gz")
    if set(data["rows"]) != set(keys(PROFILES)) or set(data["extra"]) != set(keys(ALLOC)):
        raise ValueError(f"incomplete cases at {folder}")
    work = {}
    allocations = {k: v[0] for k, v in data["rows"].items()}
    allocations.update(data["extra"])
    for key, counts in allocations.items():
        small, large = counts
        if len(small) != 2 or min(small) < 0 or large != [2*x for x in small]:
            raise ValueError(f"inconsistent allocations at {key}")
        if key.endswith("/write") and any(small):
            raise ValueError(f"unexpected write allocation at {key}")
        ir = None
        if key in data["rows"]:
            a, b = data["rows"][key][1]
            if not b > a > 0:
                raise ValueError(f"bad instruction count at {key}")
            ir = (b - a) / 500
        work[key] = (ir, *(x/500 for x in small))
    return work, data["sha256"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--results", type=Path, default=HERE)
    parser.add_argument("--case", choices=sorted({c for c, _ in TIMED}))
    parser.add_argument("--swap", action="store_true")
    args = parser.parse_args()
    if args.capture:
        capture()
        check(Path("."))
    else:
        from compare import report
        report(args.results, args.case, args.swap)
