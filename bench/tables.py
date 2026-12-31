#!/usr/bin/env python3
"""Check release samples and print Markdown tables from the repository root."""
import argparse
import csv
import gzip
import json
import math
from collections import defaultdict
from itertools import product
from pathlib import Path
from runpy import run_path
from statistics import median


def check(ok, message):
    if not ok:
        raise ValueError(message)


def table(columns, rows):
    names = {"upb": "C upb", "upb-fast": "C upb FASTTABLE", "google": "Google Rust upb",
             "upb-35-clang": "35.1 clang", "upb-36-clang": "36.2 clang", "upb-main-clang": "main clang",
             "current": "pbrs", "base": "Before", "before": "Before", "native": "pbrs-grpc", "tonic": "Tonic", "prost": "Prost"}
    print("|", " | ".join(names.get(col, col) for col in columns), "|")
    print("| --- |" + " ---: |" * (len(columns) - 1))
    for row in rows:
        print("|", " | ".join(row), "|")


def read(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", newline="") as file:
        for row in csv.DictReader(file):
            check(None not in row and None not in row.values(), f"malformed row in {path}")
            yield row


def add(data, key, block, role, value):
    group = data[key][block]
    check(role not in group, f"duplicate {key} {block} {role}")
    group[role] = value


def complete(data, keys, blocks, roles):
    check(set(data) == keys, f"workload mismatch {set(data) ^ keys}")
    for key, group in data.items():
        check(set(group) == blocks, f"missing or unexpected blocks for {key}")
        for block, arm in group.items():
            check(set(arm) == roles, f"arm mismatch {key} {block} {set(arm) ^ roles}")


def cpu_rows(data, candidate, previous, peers):
    for op in sorted({op for _, op in data}):
        selected = {case: group for (case, work), group in data.items() if work == op}
        ratios = {ref: {case: median(arm[ref] / arm[candidate] for arm in group.values())
                        for case, group in selected.items()} for ref in [previous, *peers]}
        wins = [sum(r > 1 for r in results.values()) for results in ratios.values()]
        target = sum(min(ratios[ref][case] for ref in peers) >= 1.5 for case in selected)
        slow, case, peer = min((ratios[p][c], c, p) for p in peers for c in selected)
        yield [op, *(f"{n}/{len(selected)}" for n in [*wins, target]), f"{slow:.2f}× {case} ({peer})"]


def case_rows(data, candidate, previous, peers):
    for (case, operation), group in sorted(data.items()):
        runs = group.values()
        times = [median(arm[role] for arm in runs) for role in (previous, candidate, *peers)]
        wins = sum(arm[candidate] < arm[previous] for arm in runs)
        ratios = [median(arm[peer] / arm[candidate] for arm in runs) for peer in (previous, *peers)]
        # When a trial is rejected, the previous decoder is still shipping.
        # Its relative speed cannot be reconstructed from two median ratios.
        ratios.extend(median(arm[peer] / arm[previous] for arm in runs) for peer in peers)
        yield [case, operation, *(f"{t:,.1f}" for t in times), f"{wins}/{len(runs)}",
               *(f"{r:.2f}×" for r in ratios)]


def fastest(group, builds):
    """The C build with the lowest median time for one case."""
    return min(builds, key=lambda build: median(arm[build] for arm in group.values()))


def fastest_rows(data, builds):
    """Count wins against each C build, and against the fastest for each case."""
    for op in sorted({op for _, op in data}):
        wins, ratios = defaultdict(int), {}
        for (case, work), group in data.items():
            if work != op:
                continue
            ratio = {ref: median(arm[ref] / arm["current"] for arm in group.values()) for ref in (*builds, "google")}
            for ref, value in ratio.items():
                wins[ref] += value > 1
            best = fastest(group, builds)
            ratios[case] = ratio[best], best
        case = min(ratios, key=ratios.get)
        yield [op, *(f"{wins[ref]}/{len(ratios)}" for ref in (*builds, "google")),
               f"{sum(r > 1 for r, _ in ratios.values())}/{len(ratios)}",
               f"{ratios[case][0]:.2f}× {case} ({ratios[case][1]})"]


def fastest_cases(data, builds):
    for (case, op), group in sorted(data.items()):
        best = fastest(group, builds)
        times = [median(arm[role] for arm in group.values()) for role in ("current", *builds, "google")]
        ratios = [median(arm[ref] / arm["current"] for arm in group.values()) for ref in (best, "google")]
        yield [case, op, *(f"{t:,.1f}" for t in times), best, *(f"{r:.2f}×" for r in ratios)]


def cpu(args):
    path, = args.csv
    kernel = args.suite.startswith("kernel")
    data = defaultdict(lambda: defaultdict(dict))
    order, sizes = {}, {}
    for row in read(path):
        key = row["case"], row["operation"]
        if kernel:
            block, role = int(row["block"]), row["role"]
            n = int(row["batch"]) * 256
            positions = row["order"].split("/")
            check(positions == order.setdefault((key, block), positions), f"inconsistent order {key}")
            check(0 < int(row["batch_p50_ns"]) <= int(row["batch_p99_ns"]), f"batch latency {key}")
        else:
            block, role = int(row["pair"]), row["backend"]
            n = int(row["iterations"])
            check(int(row["wall_ns"]) > 0, f"wall time {key}")
        check(n > 0 and sizes.setdefault(key[0], n) == n and int(row["cpu_ns"]) > 0, f"invalid totals {key}")
        add(data, key, block, role, int(row["cpu_ns"]) / n)

    if kernel:
        driver = run_path("bench/kernel/compare.py")
        batch = {(case[0], op) for case in driver["cases"]() for op in driver["batch_operations"](case)}
        records = {(name, op) for name, op, *_ in driver["record_inputs"]()}
        groups = [("Batch", batch), ("Mixed records", records)]
        if args.suite == "kernel-corpus":
            groups = [("Different messages", {(f"{schema}_{tier}", op) for schema, tier, _ in driver["fixtures"]()
                                              for op in driver["corpus_operations"](schema)})]
        check(set(data) == set().union(*(keys for _, keys in groups)), "kernel workloads changed or incomplete")
        present = {role for group in data.values() for arm in group.values() for role in arm}
        candidate, previous = "current", "base" if "base" in present else None
    else:
        driver = run_path("tests/proof/codec_benchmark/measure.py")
        cases = driver[args.suite.upper() + "_CASES"]
        groups = [(args.suite.capitalize(), set(product(cases, (*driver["OPS"], "round_trip"))))]
        candidate, previous = "pbrs", "before"

    for title, keys in groups:
        group = {k: data[k] for k in keys} if kernel else data
        builds = [role for role in driver["C_BUILDS"] if role in present] if kernel else []
        peers = [*builds, "google"] if kernel else ["prost"]
        roles = {candidate, *peers, *filter(None, [previous])}
        blocks = set(range(2 * len(roles) if kernel else args.blocks or 10))
        complete(group, keys, blocks, roles)
        if kernel:
            for key in keys:
                check(all(list(group[key][b]) == order[key, b] for b in blocks), f"row order {key}")
                plan = [order[key, b] for b in blocks]
                check(all(set(row) == roles and len(row) == len(roles) for row in plan), f"bad order {key}")
                check(all(sorted(pos) == sorted(list(roles) * 2) for pos in zip(*plan)), f"unbalanced {key}")
        print(f"\n### {title}\n")
        if not previous:
            if args.cases:
                table(["Case", "Work", candidate, *builds, "google", "Fastest C", "vs fastest C", "vs Google"],
                      fastest_cases(group, builds))
            else:
                table(["Work", *(f"vs {ref}" for ref in peers), "vs fastest C", "Lowest pbrs speedup"],
                      fastest_rows(group, builds))
            continue
        if args.cases:
            table(["Case", "Work", previous, "pbrs", *peers, "Wins vs before", "vs before",
                   *(f"vs {peer}" for peer in peers), *(f"Before vs {peer}" for peer in peers)],
                  case_rows(group, candidate, previous, peers))
            continue
        table(["Work", previous, *peers, "≥1.5× all peers", "Lowest pbrs speedup"],
              cpu_rows(group, candidate, previous, peers))


def verify_workers(row, report):
    """Allow explicit client overrides only in diagnostic captures."""
    cell = report["cell"]
    env = report["environment"]
    client_env = report.get("client_environment", env)
    check(row["workers"] == str(cell["workers"]) == env.get("TOKIO_WORKER_THREADS"),
          "mismatched server workers")
    check(row.get("client_workers", row["workers"]) == str(cell.get("client_workers", cell["workers"]))
          == client_env.get("TOKIO_WORKER_THREADS"), "mismatched client workers")


def verify_connections(expected, command):
    """The smoke runner always passes an explicit --connections=N to the client."""
    flags = [arg for arg in command if arg.partition("=")[0] == "--connections"]
    check(flags == [f"--connections={expected}"], "mismatched client connections")


def verify_rpc(validate, path, row, n):
    label = "-".join(row[k] for k in ("repeat", "shape", "stream_messages", "client", "server"))
    directory = path.parent / label / str(n)
    report = json.loads((directory / "run.json").read_text())
    metrics = report["metrics"]
    validate(metrics)
    cell = report["cell"]
    verify_workers(row, report)
    verify_connections(row["connections"], report["commands"]["client"])
    for key in ("repeat", "shape", "stream_messages", "payload_bytes", "in_flight",
                "connections", "compression", "tls", "first_response", "direct_replies"):
        check(str(cell[key]) == row[key], f"mismatched {key} in {directory}")
    for side, index in (("client", 0), ("server", 2)):
        mask = row.get(side + "_cpus")
        check(mask == cell.get(side + "_cpus"), f"{side} CPU mask {directory}")
        if mask:
            check(report["commands"][side][:3] == ["taskset", "-c", mask], f"{side} affinity {directory}")
        transport = "native" if row[side] == "before" else row[side]
        check(cell["pair"][index:index + 2] == [transport, row[side + "_codec"]], f"{side} transport in {directory}")
    warmup = int(row.get("warmup_rpcs", 0))
    check(warmup == cell.get("warmup_rpcs", 0) == metrics.get("warmup_successful_rpcs", 0), f"warmup {directory}")
    check(report["passed"] and metrics["successful_rpcs"] == n, f"failed run {directory}")
    check(math.isclose(float(row["rpc_s"]), n * 1e9 / metrics["duration_nanos"]), f"rate {directory}")
    for side, key in (("client", "client_lifetime_cpu_seconds"), ("server", "server_cpu_during_client_seconds")):
        check(float(row[f"{side}_cpu_s"]) == report[key], f"{side} CPU {directory}")
    ready = next(line for line in (directory / "server.stdout").read_text().splitlines() if line.startswith("READY "))
    fields = dict(w.split("=", 1) for w in ready.split()[1:] if "=" in w)
    check(fields.get("transport") == cell["pair"][2] and fields.get("compression") == row["compression"],
          f"server transport {directory}")
    if "codec" in fields or (row.get("noise") == "True" and row["server_codec"] == "pbrs"):
        check(fields.get("codec") == row["server_codec"], f"server codec {directory}")
    line = next(s for s in (directory / "client.stdout").read_text().splitlines() if s.startswith("running load benchmark"))
    seen = dict(w.split("=", 1) for w in line.replace(",", " ").split() if "=" in w)
    want = dict(transport=cell["pair"][0], codec=row["client_codec"], distribution="closed", tls=row["tls"].lower(),
                shape=row["shape"], stream_msgs=row["stream_messages"], max_in_flight=row["in_flight"],
                req_bytes=row["payload_bytes"], resp_bytes=row["payload_bytes"], window_mode="default")
    if "rate" in row:
        rate = int(row["rate"])
        check(rate > 0 and cell.get("rate") == rate, f"offered rate {directory}")
        want.update(distribution="constant", rate=f"Some({rate}.0)")
    check(all(seen.get(k) == v for k, v in want.items()), f"client settings {directory}")
    if row["direct_replies"] == "True":
        check(fields.get("direct_replies") == "true", f"direct producer unavailable {directory}")
    elif row["server_codec"] == "prost" or row.get("noise") == "True":
        check(fields.get("response_channel_depth") == "8", f"unexpected queue depth {directory}")
    if row.get("noise") == "True":
        check(str(cell.get("noise")) == "True", f"noise disabled {directory}")
        size = int(row["payload_bytes"])
        expected = dict(payload_pattern="noise", payload_seed=20261026, payload_validation="full-body",
                        payload_request_bytes=size, payload_response_bytes=size)
        check(all(fields.get(k) == str(v) and metrics.get(k) == v for k, v in expected.items()), f"fixture {directory}")
    else:
        check(fields.get("payload_pattern") == metrics.get("payload_pattern") == "zero", f"payload {directory}")
        check(metrics.get("payload_validation") == "length-only", f"validation {directory}")
    first = row["first_response"] == "True"
    check(metrics.get("first_response_samples", 0) == (n if first else 0), f"first replies {directory}")
    for prefix, key in [("", "e2e")] + ([("first_", "first_response")] if first else []):
        latency = metrics[key + "_latency_nanos"]
        check(latency["histogram"]["total_count"] == n, f"latency population {directory}")
        for q in ("p50", "p99"):
            check(int(row[prefix + q + "_ns"]) == latency[q + "_nanos"], f"{key} {q} {directory}")


def rpc_rows(data, keys, names, side, first):
    for key in keys:
        runs = {}
        for name in names:
            pair = ("tonic" if side == "server" else name, "tonic" if side == "client" else name)
            runs[name] = [arm[pair] for arm in data[key].values()]
        rates = [f"{median(float(r['rpc_s']) for r in runs[name]):,.0f}" for name in names]
        comparisons = []
        for peer in names[1:]:
            ratios = [float(a["rpc_s"]) / float(b["rpc_s"])
                      for a, b in zip(runs["native"], runs[peer], strict=True)]
            wins = sum(r > 1 for r in ratios)
            comparisons.append(f"{median(ratios):.3f}× · {wins}/{len(ratios)}")
        endpoints = ("client", "server") if side == "pair" else (side,)
        latency, costs = [], []
        for name in names[:2]:
            cost = median(sum(float(r[s + "_cpu_s"]) for s in endpoints) * 1e6 / int(r["calls"]) for r in runs[name])
            costs.append(f"{cost:.1f}")
        fields = ["p50_ns", "p99_ns"]
        if first:
            fields.append("first_p99_ns")
        for field in fields:
            values = [median(int(r[field]) for r in runs[name]) / 1000 for name in names[:2]]
            enough = field == "p50_ns" or int(runs["native"][0]["calls"]) >= 10000
            latency.append(" / ".join(f"{v:,.1f}" for v in values) if enough else "—")
        yield [f"{key[0]} × {key[1]}", *rates, *comparisons, " / ".join(costs), *latency]


def rpc(args):
    validate = run_path("scripts/grpc-load-smoke.py")["validate_metrics"]
    data = defaultdict(lambda: defaultdict(dict))
    calls, settings, codecs = {}, set(), {}
    for index, path in enumerate(args.csv):
        for row in read(path):
            check(row.get("client_workers", row["workers"]) == row["workers"], "unequal worker counts")
            check(int(row["workers"]) > 0, "worker count must be positive")
            key = row["shape"], int(row["stream_messages"])
            role = row["client"], row["server"]
            masks = (row.get("server_cpus"), row.get("client_cpus"))
            if (int(row["repeat"]) // 2) % 2:
                masks = masks[::-1]
            for side in ("client", "server"):
                transport = "native" if row[side] == "before" else row[side]
                codec = row[side + "_codec"]
                check(codec in ("prost", "pbrs") and codecs.setdefault(transport, codec) == codec,
                      f"inconsistent codec for {transport}")
            config = ("payload_bytes", "workers", "in_flight", "connections", "tls", "compression",
                      "noise", "warmup_rpcs", "first_response", "direct_replies")
            settings.add((masks, row.get("rate"), *(row.get(k) for k in config)))
            n = int(row["calls"])
            check(n > 0 and calls.setdefault(key, n) == n, f"calls differ {key}")
            check(0 < int(row["p50_ns"]) <= int(row["p99_ns"]), f"latency {key}")
            if row["first_response"] == "True":
                check(0 < int(row["first_p50_ns"]) <= int(row["first_p99_ns"]) <= int(row["p99_ns"]), f"first {key}")
            for field in ("rpc_s", "client_cpu_s", "server_cpu_s"):
                check(0 < float(row[field]) < math.inf, f"{field} {key}")
            if args.check_runs:
                verify_rpc(validate, path, row, n)
            add(data, key, (index, int(row["repeat"])), role, row)
    check(len(settings) == 1, "mixed or missing RPC profiles")
    profile, = settings
    a, b = profile[0]
    if a or b:
        x, y = a.split(","), b.split(",")
        check(len(x) == len(y) and len(set(x + y)) == len(x + y), "overlapping or unequal CPU assignments")
    first, direct = profile[-2] == "True", profile[-1] == "True"
    shapes = run_path("bench/rpc.py")["SHAPES"]
    keys = [(s, n) for s in shapes for n in shapes[s] if not (first or direct) or s == "server_stream"]
    if args.uploads:
        check(not (first or direct), "uploads cannot stream replies")
        keys = [("client_stream", args.uploads)]
    elif args.replies:
        check(args.replies > 1 or not (first or direct), "unary cannot stream replies")
        keys = [("unary" if args.replies == 1 else "server_stream", args.replies)]
    names = ("native", "tonic") if direct or args.current_only else ("native", "tonic", "before")
    check(not direct or set(codecs.values()) == {"prost"}, "direct replies require Prost")
    complete(data, set(keys), set(product(range(len(args.csv)), range(args.blocks or 6))), set(product(names, repeat=2)))
    print(f"Native codec · {codecs['native']}   Tonic codec · {codecs['tonic']}")
    for side in ("client", "server", "pair"):
        print(f"\n### {side.capitalize()}\n")
        table(["Work", *names, *(f"vs {n.title()}" for n in names[1:]),
               "CPU µs", "p50 µs", "p99 µs", *(["First p99 µs"] if first else [])],
              rpc_rows(data, keys, names, side, first))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", choices=("short", "packed", "shuffled", "kernel", "kernel-corpus", "rpc"))
    parser.add_argument("csv", nargs="+", type=Path)
    parser.add_argument("--blocks", type=int)
    parser.add_argument("--cases", action="store_true",
                        help="show CPU ns per operation and paired speedups for each individual case")
    bench = run_path("bench/rpc.py")
    selector = parser.add_mutually_exclusive_group()
    selector.add_argument("--uploads", type=int, choices=bench["SHAPES"]["client_stream"],
                          help="check one client-streaming request count")
    selector.add_argument("--replies", type=int, choices=bench["REPLIES"],
                          help="check one RPC reply count instead of the full matrix")
    parser.add_argument("--current-only", action="store_true", help="expect both stacks without a historical build")
    parser.add_argument("--check-runs", action="store_true", help="verify RPC samples against endpoint reports")
    args = parser.parse_args()
    check(len({p.resolve() for p in args.csv}) == len(args.csv), "duplicate input")
    check(args.suite == "rpc" or not (args.replies or args.uploads),
          "--replies and --uploads require the rpc suite")
    check(args.suite != "rpc" or not args.cases, "RPC tables already list each case")
    if args.suite == "rpc":
        rpc(args)
    else:
        cpu(args)
