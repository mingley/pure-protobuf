"""Show repeatable changes against the base separately from the Prost goal."""
from pathlib import Path
import sys

import fallback
import report

HERE = Path(__file__).resolve().parent
target = ("latefirst9", "lateforward9", "latethenread9", "sharelastnegfirst9")
guards = ("sharelatefirst9", "sharelateagain9", "sharelateforward9",
          "sharelatethenread9", "sharelatethenedit9", "sharelatefullforward9")


def counts(data):
    ((small, large), (a, b)) = data
    assert large == [2 * v for v in small]
    return ((b - a) / 500, small[0] / 500, small[1] / 500)


def work_limits(folder):
    """Check all three links or panels against their own baselines."""
    totals = reduced = saved = 0
    worst = (0, "")
    for group in ("", "controls", "original"):
        old = report.load(HERE / group / "old/work.json.gz")
        path = (folder / group / "new/work.json.gz" if folder == HERE or not group
                else folder / (group + ".json.gz"))
        new = report.load(path)
        assert old["base"] == new["base"] == fallback.suite.collect.BASE
        assert old["rows"].keys() == new["rows"].keys()
        if not group:
            hashes = new["sha256"]
        elif group == "controls":
            assert new["sha256"] == hashes
        for key, row in new["rows"].items():
            if "/pbrs/" not in key:
                continue
            before, after = counts(old["rows"][key]), counts(row)
            if any(y > x * 1.01 for x, y in zip(before, after)):
                raise ValueError(f"{key} crossed the 1% work limit")
            totals += 1
            reduced += after[0] <= before[0] * 0.98
            saved += after[1] < before[1]
            worst = max(worst, (after[0] / before[0] - 1, key))
            if key in ("sharelastnegfirst22/pbrs/rpc", "sharelastnegfirst23/pbrs/rpc",
                       "sharelastnegfirst24/pbrs/rpc"):
                print(key, "requests", before[1], "to", after[1])
    print(totals, "work cases,", reduced, "at least 2% fewer instructions,",
          saved, "fewer allocations")
    print(f"Largest instruction increase {worst[0]:.3%} in {worst[1]}")


def screen(name):
    base = report.load(HERE / "old/work.json.gz")
    controls = report.load(HERE / "controls/old/work.json.gz")
    trial = report.load(HERE / "held" / (name + ".json.gz"))
    assert trial["base"] == base["base"] == controls["base"]
    previous = base["rows"] | controls["rows"]

    failures = 0
    for key, row in trial["rows"].items():
        before, after = counts(previous[key]), counts(row)
        if any(y > x * 1.01 for x, y in zip(before, after)):
            print(key, before, after)
            failures += 1
    print(name, failures, "over the 1% work limit out of", len(trial["rows"]))
    folder = HERE / "held" / name
    candidate = report.load(folder / "new/work.json.gz")
    assert candidate["sha256"] == trial["sha256"]
    if name == "prepared":
        work_limits(folder)
    compare(folder)


def compare(folder):
    hashes, work = report.work(folder)
    samples = report.read_times(folder, hashes)
    repeat = report.load(folder / "recheck.json.gz")
    for build in ("old", "new"):
        if repeat["sha256"][build] != hashes[build]["field.time"]:
            raise ValueError("repeat and paired executables differ")
    print("CPU time and elapsed time across both CPUs, base / candidate")
    print(f"{'operation':25} {'Ir base/new':>13}   paired range   repeat range   Prost / new")
    losses = []
    behind = []
    for case in fallback.suite.cases:
        key = f"/{case}/pbrs/rpc"
        old, new = "old" + key, "new" + key
        primary = [report.ratio(d["rows"], old, new, clock)
                   for d in samples for clock in (1, 2)]
        repeats = [report.ratio(d["rows"], "old" + link + key, "new" + link + key, clock)
                   for d in repeat["runs"] for link in ("", "2") for clock in (1, 2)]
        prost = [report.versus_prost(d["rows"], case, "rpc", "new", clock)
                 for d in samples for clock in (1, 2)]
        if max(primary + repeats) < 0.98:
            losses.append(case)
        if max(prost) < 1:
            behind.append(case)
        if case in target + guards or "--all" in sys.argv[1:]:
            print(f"{case:25} {work[old][0]:6.0f}/{work[new][0]:<6.0f}",
                  *(f"  {min(a):.3f}–{max(a):.3f}" for a in (primary, repeats, prost)))
    print("Below 0.98x base across every paired and repeat ratio", *losses)
    print("Behind Prost on both clocks and CPUs", *behind)


if __name__ == "__main__":
    if "--held" in sys.argv[1:]:
        for path in sorted((HERE / "held").glob("*.json.gz")):
            screen(path.name.removesuffix(".json.gz"))
    else:
        work_limits(HERE)
        compare(HERE)
