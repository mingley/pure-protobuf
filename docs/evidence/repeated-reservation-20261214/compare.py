"""Verify instruction, allocation and latency data for each linked consumer."""
from statistics import median

from measure import ALLOC, CORE, LINKS, PROFILES, TIMED, check, collect, keys, load
import time_runs as timing


def percentiles(histograms):
    if len(histograms) != 2:
        raise ValueError("missing histogram")
    combined = []
    for hist in histograms:
        if sum(n for _, n in hist) != timing.SAMPLES or any(ns < 0 or n <= 0 for ns, n in hist):
            raise ValueError("invalid observations")
        combined.extend(hist)
    total = 0
    points = []
    for ns, count in sorted(combined):
        total += count
        while len(points) < 2 and total * 100 >= (50, 99)[len(points)] * timing.SAMPLES * 2:
            points.append(ns)
    return "/".join(map(str, points))


def span(values):
    return f"{min(values):.3f}–{max(values):.3f}"


def report(folder, detail, swap):
    seen = set()
    rows = []
    work = {}
    cpus = set()
    label = "swap" if swap else "times"
    for link in LINKS:
        data = load(folder / f"{label}-{link}.json.gz")
        if swap:
            other = LINKS[1 - LINKS.index(link)]
            if data["cpu"] != load(folder / f"times-{other}.json.gz")["cpu"]:
                raise ValueError("expected swapped CPU assignments")
        cpus.add(data["cpu"])
        if (data["rows"].keys() != set(timing.keys(TIMED))
                or data["tails"].keys() != set(timing.keys(timing.TAILS))
                or data["iterations"] != {c: timing.iterations(c) for c, _ in TIMED}):
            raise ValueError("missing or incorrect timing case")
        for b in timing.BUILDS:
            costs, hashes = check(folder / b / link)
            if b in work and costs != work[b]:
                raise ValueError(f"inconsistent work across links in {b}")
            work[b] = costs
            if hashes != data["sha256"][b] or set(hashes) != {"field.time", "field.alloc"}:
                raise ValueError("mixed executables")
            for digest in hashes.values():
                if len(digest) != 64 or digest in seen:
                    raise ValueError("missing or repeated binary")
                seen.add(digest)
        for name, samples in data["rows"].items():
            if len(samples) != collect.BLOCKS or any(len(t) != 2 or min(t) <= 0 for t in samples):
                raise ValueError(f"incomplete samples for {name}")
        rows.append(data["rows"])
        if detail:
            print(link, "median CPU / elapsed ns per operation")
            for name, samples in data["rows"].items():
                if name.startswith(detail + "/"):
                    times = [median(s[i] for s in samples)/timing.iterations(detail) for i in (0, 1)]
                    print(f"  {name:40} {times[0]:.2f}/{times[1]:.2f}")
        print(link, "CPU", data["cpu"], "throttle events", data["throttled"],
              "empty p50/p99 ns", percentiles(data["clocks"]))
        print("p50/p99 ns, previous, updated, Prost in previous and updated builds")
        for c, op in timing.TAILS:
            if detail and c != detail:
                continue
            print(f"{c}/{op:6}", *(percentiles(data["tails"][timing.key(c, op, b, peer)])
                                    for peer in collect.PEERS for b in timing.BUILDS))
    if len(cpus) != 2:
        raise ValueError("expected two CPUs")
    if not detail:
        changes = []
        for name, old in work["base"].items():
            if "/pbrs/" not in name:
                continue
            new = work["bounded"][name]
            if old[0] is not None:
                changes.append((100 * (new[0] / old[0] - 1), name))
            if new[1] > old[1] or new[2] > old[2]:
                print("Allocation increase", name, old[1:], new[1:])
        print("Largest instruction increase (%)", *max(changes))
        targets = [f"{c}/pbrs/parse" for c in CORE]
        reductions = [100 * (1 - work["bounded"][k][2] / work["base"][k][2]) for k in targets]
        print("Requested byte reduction (%) on six target parses", span(reductions))
    print("Instructions, calls, requested bytes (previous → updated)")
    for name in keys(PROFILES + ALLOC):
        old, new = (work[b][name] for b in timing.BUILDS)
        if detail and not name.startswith(detail + "/"):
            continue
        metrics = ["-" if x is None else f"{x:g}→{y:g}" for x, y in zip(old, new)]
        print(f"{name:40}", *metrics)
    print("Process CPU and elapsed ratios, previous / updated and Prost / updated")
    for c, op in TIMED:
        if detail and c != detail:
            continue
        pairs = []
        for peer in collect.PEERS:
            values = []
            for results in rows:
                current = results[timing.key(c, op, "bounded", "pbrs")]
                old = results[timing.key(c, op, "base", peer)]
                ref = results[timing.key(c, op, "bounded", peer)]
                for clock in (0, 1):
                    previous = median(a[clock] / b[clock] for a, b in zip(old, current))
                    if peer == "prost":
                        previous = min(previous, median(a[clock] / b[clock] for a, b in zip(ref, current)))
                    values.append(previous)
            pairs.append(span(values))
        print(f"{c:24} {op:6}", *pairs)
