"""Verify the two executable layouts and report matched per-operation results."""
from statistics import median

from live import (
    CELLS, LINKS, LIVE, OUTPUT, PARSE, PROFILES, TAILS, WITH_WARMUP, WRITES,
    collect, key, load,
)


def keys(cases):
    return {key(case, n, peer) for case, n in cases for peer in collect.PEERS}


def read(folder, seen):
    times = load(folder / "times.json.gz")
    retained = load(folder / "retained.json.gz")
    extra = [(case, str(WITH_WARMUP)) for case in OUTPUT]
    if (retained["rows"].keys() != keys(extra) or retained["tails"]
            or any(times[k] != retained[k] for k in ("writes", "cpu", "sha256"))):
        raise ValueError(f"unmatched warm-up control in {folder}")
    work = load(folder / "work.json.gz")
    hashes = work["sha256"]
    if (times["writes"] != WRITES or times["sha256"] != hashes or
            set(hashes) != {"field.time", "field.alloc"} or
            times["rows"].keys() != keys(CELLS) or work["rows"].keys() != keys(PROFILES)
            or times["tails"].keys() != keys(TAILS)):
        raise ValueError(f"inconsistent cases or builds in {folder}")
    for digest in hashes.values():
        if len(digest) != 64 or digest in seen:
            raise ValueError("duplicate or missing executable")
        seen.add(digest)
    times["rows"].update(retained["rows"])
    for name, samples in times["rows"].items():
        if len(samples) != collect.BLOCKS or any(len(s) != 2 or min(s) <= 0 for s in samples):
            raise ValueError(f"incomplete time data at {name}")
    metrics = {}
    for name, ((small, large), (a, b)) in work["rows"].items():
        if (len(small) != 2 or min(small) < 0 or large != [2*x for x in small]
                or not b > a > 0 or (not name.endswith("/parse") and any(small))):
            raise ValueError(f"inconsistent work at {name}")
        metrics[name] = ((a/500, b/1000), *(x/500 for x in small))
    tails = {name: percentiles(hist) for name, hist in times["tails"].items()}
    print(folder.name, "CPU", times["cpu"], "throttle events", times["throttled"], retained["throttled"],
          "empty clock p50/p99 ns", percentiles(times["clocks"]))
    return times["rows"], metrics, tails, times["cpu"]


def percentiles(histograms):
    if len(histograms) != 2:
        raise ValueError("missing tail measurements")
    combined = []
    for hist in histograms:
        if sum(n for _, n in hist) != WRITES or any(ns < 0 or n <= 0 for ns, n in hist):
            raise ValueError("invalid latency histogram")
        combined.extend((ns, n) for ns, n in hist)
    cumulative, values = 0, []
    for ns, count in sorted(combined):
        cumulative += count
        while len(values) < 2 and cumulative * 100 >= (50, 99)[len(values)] * WRITES * 2:
            values.append(ns)
    return "/".join(map(str, values))


def span(values):
    return f"{min(values):.3f}–{max(values):.3f}"


def time_ratio(links, names):
    pbrs, prost = names
    return span([
        median(a[clock] / b[clock] for a, b in zip(rows[prost], rows[pbrs], strict=True))
        for rows, _, _, _ in links for clock in (0, 1)
    ])


def show(root, detail):
    seen = set()
    builds = {}
    for label in ("base", "guarded"):
        print(label)
        builds[label] = [read(root / label / link, seen) for link in LINKS]
    before, after = builds["base"], builds["guarded"]
    if len({d[3] for d in before}) != 2 or [d[3] for d in before] != [d[3] for d in after]:
        raise ValueError("expected the same two CPUs")

    print("Parse, Ir per op across windows, then calls and bytes (base/guarded)")
    for case in PARSE:
        for peer in collect.PEERS:
            name = key(case, "parse", peer)
            ranges = []
            counts = []
            for build in (before, after):
                allocations = {link[1][name][1:] for link in build}
                if len(allocations) != 1:
                    raise ValueError(f"allocation counts changed across links at {name}")
                counts.append(allocations.pop())
                ranges.append(span([ir for link in build for ir in link[1][name][0]]))
            print(f"{name:39}", *ranges, *(f"{x:g}/{y:g}" for x, y in zip(*counts)))

    print("Warmed write, Ir per op across windows (no allocations)")
    for case, n in PROFILES[len(PARSE):]:
        for peer in collect.PEERS:
            name = key(case, n, peer)
            print(f"{name:39}", *(span([ir for link in build for ir in link[1][name][0]])
                                        for build in (before, after)))

    print("Parse, Prost / pbrs process CPU and elapsed ranges, base then guarded")
    for case in PARSE:
        names = [key(case, "parse", peer) for peer in collect.PEERS]
        print(f"{case:23}", *(time_ratio(build, names) for build in (before, after)))

    print("Write, Prost / pbrs, process CPU and elapsed ranges across links")
    print("headers                      build", *LIVE, WITH_WARMUP)
    for case in OUTPUT:
        for label, links in builds.items():
            cells = []
            for live in (*LIVE, WITH_WARMUP):
                names = [key(case, live, peer) for peer in collect.PEERS]
                cells.append(time_ratio(links, names))
                if detail == case:
                    for rows, _, tails, cpu in links:
                        for name in names:
                            per_op = [median(s[i]/WRITES for s in rows[name]) for i in (0, 1)]
                            print(f"  {label} CPU {cpu} {name} CPU/wall ns "
                                  f"{per_op[0]:.2f}/{per_op[1]:.2f} p50/p99 {tails.get(name, '-')}")
            print(f"{case:25} {label:7}", *cells)
