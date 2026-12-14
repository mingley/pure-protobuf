"""Pair the current generator and unified loop, keeping each link separate."""
from pathlib import Path
import runpy
import sys

here = Path(__file__).resolve().parent
m = runpy.run_path(str(here / "maps.py"))
collect = m["collect"]
cases = m["TARGETS"] + [
    "sharereuse0", "sharereuse2", "borrowreuse0", "borrowreuse2",
    "sharehighreuse1", "sharehighreuse2", "sharehighreuse16",
    "sharekeyedgereuse1", "sharekeyoverreuse1", "sharevalueedgereuse2",
    "sharevalueoverreuse2", "widereuse5", "sharefresh1", "borrowfresh16",
]
swap = sys.argv[1:2] == ["--swap"]
if swap:
    sys.argv.pop(1)
    collect.SAMPLES = 640
    cases = m["TARGETS"] + [
        "sharehighreuse16", "sharevalueedgereuse2", "sharevalueoverreuse2", "widereuse5"
    ]
collect.CASES = dict.fromkeys(cases, 2048)

if __name__ == "__main__" and sys.argv[1:2] == ["--cpus"]:
    collect.main()
elif __name__ == "__main__":
    from report import KEYS, detail, load, percentile, ratio, read_times, versus_prost

    requested = sys.argv[1:]
    root = here
    if requested[:1] == ["--results"] and len(requested) >= 2:
        root = Path(requested[1])
        requested = requested[2:]
    if not set(requested) <= set(cases):
        sys.exit("run without arguments for the available cases")
    all_runs = []
    cpus = set()
    for link in ("old", "new"):
        values, hashes = {}, {}
        for name, folder in (("old", "base"), ("new", "unified")):
            work = load(root / folder / link / "work.json.gz")
            hashes[name] = work["sha256"]
            for key in KEYS:
                ((allocations, _), (a, b)) = work["rows"][key]
                values[f"{name}/{key}"] = [(b-a)/500, *(n/500 for n in allocations)]
        folder = root / "unified" / link
        captures = read_times(folder / "swap" if swap else folder, hashes)
        if swap:
            original = [load(folder / file)["cpu"] for file in ("paired.json.gz", "long.json.gz")]
            if [data["cpu"] for data in captures] != original[::-1]:
                raise ValueError("expected opposite CPU assignments")
        for data in captures:
            if data["cpu"] in cpus:
                raise ValueError("expected four distinct CPUs")
            cpus.add(data["cpu"])
            print(f"link {link} cpu {data['cpu']} messages {data['scale'] * 2048} "
                  f"throttle events {data['throttled']}, "
                  f"timer p50/p99 {percentile(data['timer'], 50)}/{percentile(data['timer'], 99)} ns")
            all_runs.append(data["rows"])
        for case in requested:
            print(f"link {link}, old = current generator, new = unified loop")
            detail(captures, values, case)

    if not requested:
        def span(nums):
            return f"{min(nums):.3f} - {max(nums):.3f}"

        print("case                      current / unified    Prost / current     Prost / unified")
        for case in cases:
            old, new = (f"{name}/{case}/pbrs/rpc" for name in ("old", "new"))
            ratios = [ratio(rows, old, new, clock)
                      for rows in all_runs for clock in (1, 2)]
            peers = [span([versus_prost(rows, case, "rpc", name, clock)
                           for rows in all_runs for clock in (1, 2)])
                     for name in ("old", "new")]
            print(f"{case:25} {span(ratios)}       {peers[0]}      {peers[1]}")
