"""Compare cache lookups with the existing locked consumer and replay the controls."""
import os
from pathlib import Path
from runpy import run_path
from statistics import median
import sys
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
BASE = "89e9463ff207c9ec74c45390bc21efb2e983d3df"
UPDATED = "073a4bf78f454c21030542be32f69e603b0112d9"
# Both studies already know how to run these exact readers and decode their logs.
mixed = SimpleNamespace(**run_path(str(HERE.parent / "reflection-short-read/results.py")))
controls = SimpleNamespace(**run_path(str(HERE.parent / "reflection-empty-read/results.py")))
PROGRAMS = {"old": (BASE, "native"), "new": (UPDATED, "native"),
            "peer": ("peer", "peer"), "peer-old": (BASE, "peer"), "peer-new": (UPDATED, "peer")}
MODES = ("shared", "wrapper", "tables", "private")
WIDTHS = (2, 8, 64, 256, 1024, 4096)


def timed(arms, measure, repeats=1):
    # Balance start position, then reverse the input order and program order.
    names = list(arms)
    start = mixed.counters()
    blocks = []
    for reverse in (False, True) * repeats:
        for shift in range(len(names)):
            order = names[shift:] + names[:shift]
            blocks.append({k: measure(k, "reverse" if reverse else "forward")
                           for k in (order[::-1] if reverse else order)})
    return dict(start=start, end=mixed.counters(), blocks=blocks)


def rows(cpus, *args):
    lines = mixed.run("taskset", "-c", cpus, *args).splitlines()
    return {k: list(map(int, v)) for k, *v in map(str.split, lines)}


def capture():
    data = mixed.capture(PROGRAMS)
    extra = ["peer-probe/src/main.rs", "probe/examples/sharing.rs", "probe/examples/scaling.rs",
             BASE + "-sharing", UPDATED + "-sharing",
             BASE + "-scaling", UPDATED + "-scaling"]
    data["sha256"].update(mixed.hash_files(extra))

    def repeat(name, order):
        pin, side = PROGRAMS[name]
        return {n: rows(cpus, "./" + pin + "-clocked", "time", side, n, order)
                for n, cpus in (("1", "3"), ("4", "0-3"))}

    data["repeat"] = timed(PROGRAMS, repeat)
    for block in data["repeat"]["blocks"]:
        by_count = {n: {k: entry[n] for k, entry in block.items()} for n in ("1", "4")}
        block.clear()
        block.update(by_count)

    def share(key, order):
        name, mode = key.split("-")
        return rows("1-4", "./" + PROGRAMS[name][0] + "-sharing", mode, order)

    data["ownership"] = timed([n + "-" + mode for mode in MODES for n in ("old", "new")], share)
    data["scale"] = timed(["old", "new"],
                          lambda k, _: rows("4", "./" + PROGRAMS[k][0] + "-scaling"), repeats=2)
    assert mixed.hash_files(data["sha256"]) == data["sha256"]
    mixed.save("mixed.json.gz", data)


def check_clocks(series, readers, names):
    print("  ", readers, "reader(s), ns/read", "/".join(names))
    print("  input           CPU      elapsed     p50       p99")
    assert len(series) == len(names) * 2
    for i, block in enumerate(series):
        assert set(block) == set(names)
        for measurements in block.values():
            assert list(measurements) == (mixed.CASES if i < len(names) else mixed.CASES[::-1])
            for k, (n, cpu, wall, p50, p99) in measurements.items():
                assert n == readers * (1024 if k.startswith("words.") else 16384)
                assert min(cpu, wall, p50) > 0 and p50 <= p99
    for k in mixed.CASES:
        def column(j):
            def value(row):
                return row[j] / row[0] if j in (1, 2) else row[j]
            return "/".join(str(round(median(value(p[name][k]) for p in series))) for name in names)
        print(f"{k:15}", *(column(j) for j in range(1, 5)), end="")
        if "peer" in names:
            def ratio(a, b, j):
                return median(p[a][k][j] / p[b][k][j] for p in series)
            print(f" CPU {ratio('new', 'old', 1)-1:+.1%} p99 {ratio('new', 'old', 4)-1:+.1%}"
                  f" peer/new {ratio('peer', 'new', 1):.3f}x", end="")
        print()


def throttle(name, data):
    print(name, "throttled µs", data["end"]["throttled_usec"] - data["start"]["throttled_usec"])


def report(path):
    data = mixed.load(path)
    assert data["programs"] == {k: list(v) for k, v in PROGRAMS.items()}
    print(BASE, "->", UPDATED, data["cpu"], data["quota"], data["versions"])
    print("Instructions, requests, requested bytes per read", "/".join(PROGRAMS))
    for k in mixed.CASES:
        costs = [data["cost"][name][k] for name in PROGRAMS]
        old, new, peer, peer_old, peer_new = costs
        assert min(old + new + peer) > 0 and old[1:] == new[1:]
        assert peer[1:] == peer_old[1:] == peer_new[1:]
        target = k in ("one.second", "scalar.second")
        assert new[0] <= (0.98 if target else 1.01) * old[0], k
        print(f"{k:15}", *(f"{ir/256:.1f},{a},{b}" for ir, a, b in costs),
              f"{new[0]/old[0]-1:+.2%}")
    for name, run in (("primary", data), ("repeat", data["repeat"])):
        throttle(name, run)
        for n in (1, 4):
            check_clocks([b[str(n)] for b in run["blocks"]], n, list(PROGRAMS))
    throttle("ownership", data["ownership"])
    check_clocks(data["ownership"]["blocks"], 4, [n + "-" + m for n in ("old", "new") for m in MODES])
    throttle("pool scaling", data["scale"])
    print("Types, first pass, ordered, scattered CPU, scattered p50 and p99 (ns, old/new)")
    series = data["scale"]["blocks"]
    assert len(series) == 8
    for block in series:
        assert set(block) == {"old", "new"}
        for rows in block.values():
            assert list(map(int, rows)) == list(WIDTHS)
            assert all(len(r) == 5 and min(r) > 0 and r[3] <= r[4] for r in rows.values())
    for w in WIDTHS:
        def column(j, count):
            return "/".join(str(round(median(b[k][str(w)][j] / count for b in series)))
                            for k in ("old", "new"))
        print(w, *(column(j, count) for j, count in enumerate((w, 65536, 65536, 1, 1))))


def check_controls(folder):
    controls.show(folder)
    a, b = (controls.read(folder / s / "data.json.gz") for s in controls.SIDES)
    assert (a["source"], b["source"]) == (BASE, UPDATED)
    for k in controls.CASES:
        old, new = (r["cost"]["pbrs"][k] for r in (a, b))
        assert sum(new["ir_256"].values()) <= 1.01 * sum(old["ir_256"].values()), k
        assert all(new[i] <= old[i] for i in ("requests", "requested"))
    for name, parse in (("setup", controls.setup), ("pool", controls.pools)):
        print(name, "old/new", "CPU ns," if name == "setup" else "", "requests, requested, retained")
        for x, y in zip(*(parse(folder / s / (name + ".csv")) for s in controls.SIDES), strict=True):
            assert x[0] == y[0]
            if name == "setup":
                assert all(u >= v for u, v in zip(x[-1], y[-1]))
            else:
                phase = x[0][-1]
                if phase == "warm":
                    assert x[-1][:2] == y[-1][:2]
                    # Two inline entries add eight bytes in a one-type pool.
                    assert y[-1][-1] <= x[-1][-1] + (8 if x[0][1] == "1" else 0)
                elif phase == "rest":
                    assert y[-1][0] <= x[-1][0]
            print(*x[0], f"{x[1]:.1f}/{y[1]:.1f}" if name == "setup" else "",
                  *(f"{u}/{v}" for u, v in zip(x[-1], y[-1])))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--capture":
        os.chdir(sys.argv[2])
        capture()
        report("mixed.json.gz")
    elif sys.argv[1:] == ["--controls"]:
        controls.capture()
        controls.record_setup()
        check_controls(Path.cwd())
    elif len(sys.argv) == 3 and sys.argv[1] == "--check-controls":
        check_controls(Path(sys.argv[2]))
    elif len(sys.argv) == 1:
        report(HERE / "mixed.json.gz")
        check_controls(HERE)
    else:
        raise SystemExit("usage: python3 results.py")
