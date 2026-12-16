"""Replay CL-09i. Validate sizes, pins, exact schedules, counts and both paired comparisons."""
import json
from pathlib import Path
from runpy import run_path
from statistics import median

HERE = Path(__file__).resolve().parent
runner = run_path(str(HERE.parent / "cl-09h/paired.py"))
check = runner["check"]


def load():
    pins = {}
    assignment = None
    for kind in ("both", "repeat", "tonic", "current"):
        folder = HERE / kind
        meta = json.loads((folder / "inputs.json").read_text())
        check(len(runner["cpu_sets"](meta["server_cpu"], meta["client_cpu"])) == 4,
              "expected a single pinned client and three server CPUs")
        ids = (meta["server_cpu"], meta["client_cpu"])
        check(assignment is None or ids == assignment, "different CPU assignments")
        assignment = ids
        pins[kind] = meta["sha256"]
    before, tonic = pins["both"], pins["tonic"]
    check(before == pins["repeat"], "repeat changed inputs")
    check(before.keys() == tonic.keys() and all(before[k] == tonic[k] for k in before if k != "base"),
          "control and Tonic runs need the same updated executable, fixtures and peer")
    check(before["base"] != before["candidate"] == tonic["base"], "wrong clients")
    main = pins["current"]
    check(main["candidate"] == main["base"] == before["base"]
          and main.keys() == before.keys()
          and all(main[k] == before[k] for k in before if k != "candidate"),
          "wrong main client")
    frames = (HERE / "layout.txt").read_text().splitlines()
    stack = (HERE / "stack.txt").read_text().splitlines()
    check(len(stack) == 10 and len(frames) == 6, "missing size controls")
    for i, (name, variant) in enumerate((("base", "base"), ("both", "candidate"))):
        check(frames[3*i] == "client " + before[variant], "wrong built client")
        check(stack[5*i] == f"{variant} {before[variant]}", "wrong small-stack client")
        for j, (mode, load) in enumerate(runner["CASES"], 1):
            transport, depth, calls, errors = stack[5*i+j].split()
            check(transport == mode and int(depth) == (1 if load == "pingpong" else 128)
                  and int(calls) >= 10000 and errors == "0", "small-stack control failed")
        size = int(frames[3*i+1].split()[-2])
        raw = (HERE / f"{name}.txt").read_text().splitlines()
        check(raw[0] == "wire_bytes timeout handle_bytes allocs requested_bytes" and
              raw[1:] == [f"{length} {timeout} 32 1 {size}"
                          for length in (0, 54) for timeout in ("false", "true")],
              "unpolled direct and generated controls")
    return {k: runner["read"](HERE / k, expected_tonic=(k in ("tonic", "current")))
            for k in pins}


def tables():
    data = load()
    for key, label in (("current", "main vs Tonic"), ("both", "patch vs main"),
                       ("repeat", "patch vs main repeated"), ("tonic", "patch vs Tonic")):
        group = data[key]
        total = sum(row["calls"] for runs in group.values() for row in runs)
        cpus = [r["server_cpu_s"] / r["seconds"]
                for key, runs in group.items() if key[2] == "time" for r in runs]
        print(f"- {label} · {total:,} verified RPCs, 0 errors · peak run average {max(cpus):.3f} server cores of 3")
    print()
    print("**First comparison**\n")
    comparisons(data["both"])
    print("\n**Complete repeat**\n")
    comparisons(data["repeat"])


def comparisons(before):
    print("| Transport · in flight | Allocations | Requested bytes | CPU µs | RPC/s ratio | p99 ratio | RSS KiB |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for case in runner["CASES"]:
        def arms(field, phase="time"):
            return [[r[field] for r in before[*case, phase, v]] for v in runner["VERSIONS"]]

        def med(field, digits, phase="time"):
            return " → ".join(f"{median(values):,.{digits}f}" for values in arms(field, phase))

        def ratio(field):
            old, new = arms(field)
            pairs = zip(old, new, strict=True)
            return median(b/a if field == "calls_per_s" else a/b for a, b in pairs)

        label = "TLS" if case[0] == "tls" else "Plain"
        depth = before[*case, "time", "base"][0]["in_flight"]
        print(f"| {label} · {depth} | {med('client_allocs_per_call', 2, 'alloc')} "
              f"| {med('client_alloc_bytes_per_call', 0, 'alloc')} | {med('client_cpu_us_per_call', 2)} "
              f"| {ratio('calls_per_s'):.3f}× | {ratio('p99_us'):.3f}× | {med('client_rss_kb', 0)} |")


if __name__ == "__main__":
    tables()
