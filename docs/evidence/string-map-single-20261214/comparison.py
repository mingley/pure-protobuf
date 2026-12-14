"""Validate repeated builds and apply the same per-case work limits."""
from collect import CASES
from report import BUILDS, work
from results import record_build, sizes


def show(here, targets):
    hashes, baseline = work(here / "base")
    seen = set()
    record_build(hashes, seen)
    generated = sizes(here / "base")
    trial_sources = set()
    for label in ("single", "unified"):
        folder = here / label
        hashes, trial = work(folder)
        record_build(hashes, seen)
        trial_sources.add(sizes(folder))
        if generated in trial_sources or len(trial_sources) != 1:
            raise ValueError("expected both trials to use the same new generated caller")
        misses, losses = set(), set()
        print("case                        pbrs Ir     trial Ir     change (%)   Prost Ir  allocs/bytes")
        for case in CASES:
            rows = []
            for link in BUILDS:
                key = f"{link}/{case}/pbrs/rpc"
                peer = f"{link}/{case}/prost/rpc"
                old, new = baseline[key], trial[key]
                if any(row[1:] != baseline[f"old/{case}/pbrs/rpc"][1:]
                       for row in (old, new, baseline[peer], trial[peer])):
                    raise ValueError(f"allocation differences at {key}")
                if case in targets and new[0] > old[0] * .98:
                    misses.add(case)
                if new[0] > old[0] * 1.01:
                    losses.add(case)
                rows.append((old[0], new[0], (new[0]/old[0] - 1)*100, baseline[peer][0]))

            def pair(i):
                a, b = (r[i] for r in rows)
                fmt = "+.2f" if i == 2 else ".3f" if i == 3 else "g"
                return f"{a:{fmt}}" if a == b else f"{a:{fmt}}/{b:{fmt}}"

            print(f"{case:25} {pair(0):>8} {pair(1):>12} {pair(2):>11} "
                  f"{pair(3):>14}   {old[1]:g}/{old[2]:g}")
        print("Targets below 2% savings:", ", ".join(sorted(misses)) or "none")
        print("Regressions over 1%:", ", ".join(sorted(losses)) or "none")
