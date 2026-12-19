"""Capture and audit the Linux constant-rate timer experiment, one CPU block at a time."""
import argparse
import csv
import gzip
import hashlib
import json
import os
import random
import resource
import shlex
import subprocess
from itertools import product
from pathlib import Path
from runpy import run_path
from statistics import median
from tempfile import TemporaryDirectory
from types import SimpleNamespace

PEERS = ("native", "tonic")
DRIVERS = ("before", "timer")
GAP = 20
DRIVER = Path("scripts/grpc-load-smoke.py")


def plan(block, cpus):
    sc, cc = cpus if block % 2 == 0 else reversed(cpus)
    pairs = [(c, s, 0) for c, s in product(PEERS, repeat=2)] + [("control", "", 0)]
    pairs.extend((c, "tonic", GAP) for c in PEERS)
    cells = list(enumerate(product((3250, 6500), pairs)))
    random.Random(271 + block).shuffle(cells)
    starts = [0, 1] * len(pairs)
    random.Random(537 + block % 2).shuffle(starts)
    for i, (rate, (client, server, gap)) in cells:
        # Repeat each case with drivers reversed on the same CPU assignment.
        order = DRIVERS if (starts[i] + block // 2) % 2 == 0 else reversed(DRIVERS)
        for position, driver in enumerate(order):
            yield dict(block=block, rate=rate, client=client, server=server, gap_ms=gap,
                       client_cpus=cc, server_cpus=sc if server else "", driver=driver,
                       position=position)


def throttles():
    try:
        return int(dict(s.split() for s in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())["nr_throttled"])
    except (OSError, KeyError):
        return None


def measure(run, paths, slow, work, cell):
    client = paths[cell["driver"]]
    rate, cc = cell["rate"], cell["client_cpus"]
    if not cell["server"]:
        cmd = ["taskset", "-c", cc, client, "load-control", "--distribution=constant",
               f"--rate={rate}", f"--rpc-count={rate}", "--max-in-flight=128", "--duration-secs=60"]
        proc = subprocess.run(cmd, env=dict(os.environ, TOKIO_WORKER_THREADS="2"),
                              capture_output=True, timeout=75)
        return dict(exit=proc.returncode, metrics=json.loads(proc.stdout),
                    server_cpu_s=None)

    gap = cell["gap_ms"]
    args = SimpleNamespace(binary=client, rpc_count=rate, duration=60, allocation_counts=False)
    case = dict(pair=(cell["client"], "prost", cell["server"], "prost"), shape="server_stream",
                payload_bytes=1024, stream_messages=4, in_flight=128, connections=1, workers=2,
                tls=False, compression="identity", warmup_rpcs=1 if gap else 32, rate=rate,
                repeat=cell["block"], server_cpus=cell["server_cpus"], client_cpus=cc,
                first_response=True)
    result = run(args, case, work, server_binary=slow if gap else paths["server"])
    ready = next(line for line in (work / "server.stdout").read_text().splitlines()
                 if line.startswith("READY "))
    return dict(exit=result["client_exit_code"], passed=result["passed"], ready=ready,
                early_exit=result["server_exit_before_teardown"], metrics=result["metrics"],
                client_cpu_s=result["client_lifetime_cpu_seconds"],
                server_cpu_s=result["server_cpu_during_client_seconds"])


def sample(cell, result):
    m, rate, gap = result["metrics"], cell["rate"], cell["gap_ms"]
    latency = dict.fromkeys(f"{kind}_{p}_ns" for kind in ("first", "service", "e2e")
                            for p in ("p50", "p99"))
    if not cell["server"]:
        missed, done = m["rejected_tasks"], m["completed_tasks"]
        valid = (m["kind"] == "generator_control" and m["distribution"] == "constant"
                 and m["rate"] == rate == m["requested_tasks"] == m["offered_tasks"]
                 and m["max_in_flight"] == 128 and m["dispatched_tasks"] == done
                 and m["failed_tasks"] == m["unfinished_tasks"] == 0)
    else:
        missed, done = m["queue_overflows"], m["completed_rpcs"]
        fields = dict(v.split("=", 1) for v in result["ready"].split() if "=" in v)
        valid = (result["early_exit"] is None and result["passed"] == (missed == 0)
                 and fields["transport"] == cell["server"] and int(fields.get("reply_gap_ms", 0)) == gap
                 and m["warmup_successful_rpcs"] == (1 if gap else 32)
                 and m["offered_rpcs"] == rate and m["unstarted_rpcs"] == missed
                 and m["status_errors"] == ({"QUEUE_OVERFLOW": missed} if missed else {})
                 and m["successful_rpcs"] == m["dispatched_rpcs"] == m["attempted_rpcs"] == done
                 and m["first_response_samples"] == done and "offer_trace" not in m
                 and m["failed_rpcs"] == m["unfinished_rpcs"] == m["timeouts"] == 0)
        for kind, key in (("first", "first_response"), ("service", "service"), ("e2e", "e2e")):
            dist = m[key + "_latency_nanos"]
            valid &= dist["histogram"]["total_count"] == done
            if not missed:
                for p in ("p50", "p99"):
                    latency[f"{kind}_{p}_ns"] = dist[p + "_nanos"]
    if not (valid and rate == missed + done and 0 <= missed < rate
            and m.get("first_unoffered_ns") is None and result["exit"] == int(missed > 0)):
        raise ValueError(f"accounting failure in {cell}")
    lag = m["scheduling_lag_nanos"]
    end = latency["e2e_p50_ns"]
    screen = int(10 * lag["p50"] <= end) if end else None
    return dict(cell, offered=rate, rejected=missed, completed=done, exit=result["exit"],
                throttles=result["throttles"], client_cpu_s=result["client_cpu_s"],
                server_cpu_s=result["server_cpu_s"], children_cpu_s=result["children_cpu_s"],
                voluntary=result["voluntary"], involuntary=result["involuntary"],
                median_lag_pass=screen, lag_p50_ns=lag["p50"], lag_p99_ns=lag["p99"],
                lag_max_ns=lag["max"], **latency)


def capture(args):
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    paths = {key: getattr(args, key).resolve(strict=True) for key in (*DRIVERS, "server")}
    hashes = {k: hashlib.sha256(p.read_bytes()).hexdigest() for k, p in dict(paths, harness=DRIVER).items()}
    if set(args.cpus[0].split(",")) & set(args.cpus[1].split(",")):
        raise ValueError("use separate client and server CPU masks")
    if len(set(hashes.values())) != len(hashes):
        raise ValueError("expected distinct server, before and experimental client binaries")
    run = run_path(str(DRIVER))["run_cell"]
    with TemporaryDirectory(dir=out) as scratch, gzip.open(out / f"block{args.block}.jsonl.gz", "xt") as f:
        slow = Path(scratch) / "slow"
        slow.write_text(f'#!/bin/sh\nexec {shlex.quote(str(paths["server"]))} "$@" --reply-gap-ms={GAP}\n')
        slow.chmod(0o700)
        print(json.dumps(dict(cpus=args.cpus, sha256=hashes)), file=f)
        for i, cell in enumerate(plan(args.block, args.cpus)):
            before = throttles()
            a = resource.getrusage(resource.RUSAGE_CHILDREN)
            result = measure(run, paths, slow, Path(scratch) / str(i), cell)
            b = resource.getrusage(resource.RUSAGE_CHILDREN)
            result["children_cpu_s"] = round(b.ru_utime - a.ru_utime + b.ru_stime - a.ru_stime, 6)
            result["voluntary"] = b.ru_nvcsw - a.ru_nvcsw
            result["involuntary"] = b.ru_nivcsw - a.ru_nivcsw
            if not cell["server"]:
                result["client_cpu_s"] = result["children_cpu_s"]
            after = throttles()
            result["throttles"] = None if None in (before, after) else after - before
            print(json.dumps([cell, result], separators=(",", ":")), file=f)
            f.flush()
            sample(cell, result)


def write_csv(path, rows):
    with path.open("w", newline="") as f:
        out = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        out.writeheader()
        out.writerows(rows)


def report(args):
    rows, groups, header = [], {}, None
    for block in range(4):
        with gzip.open(args.output / f"block{block}.jsonl.gz", "rt") as f:
            meta = json.loads(next(f))
            if header is None:
                header = meta
            if meta != header:
                raise ValueError("different binaries or CPU masks between blocks")
            for expected, line in zip(plan(block, meta["cpus"]), f, strict=True):
                cell, result = json.loads(line)
                if cell != expected:
                    raise ValueError(f"unexpected cell, expected {expected}")
                row = sample(cell, result)
                rows.append(row)
                key = tuple(row[k] for k in ("rate", "client", "server", "gap_ms"))
                groups.setdefault(key, {}).setdefault(block, {})[row["driver"]] = row
    summary = []
    for (rate, client, server, gap), blocks in sorted(groups.items()):
        complete = [p for p in blocks.values() if all(r["e2e_p50_ns"] for r in p.values())]
        for driver in DRIVERS:
            runs = [p[driver] for p in blocks.values()]
            item = dict(rate=rate, client=client, server=server, gap_ms=gap, driver=driver,
                        offered=sum(r["offered"] for r in runs), rejected=sum(r["rejected"] for r in runs),
                        complete=sum(r["exit"] == 0 for r in runs), paired_rpc=len(complete))
            item["full_lag_pass"] = sum(r["median_lag_pass"] == 1 for r in runs) if server else None
            for k in ("lag_p50_ns", "lag_p99_ns", "lag_max_ns", "client_cpu_s", "server_cpu_s",
                      "children_cpu_s", "voluntary", "involuntary"):
                item[k] = round(median(r[k] for r in runs), 7) if runs[0][k] is not None else None
            for k in ("first_p50_ns", "first_p99_ns", "service_p50_ns", "service_p99_ns",
                      "e2e_p50_ns", "e2e_p99_ns"):
                item[k] = median(p[driver][k] for p in complete) if complete else None
            summary.append(item)
    write_csv(args.output / "samples.csv", rows)
    write_csv(args.output / "summary.csv", summary)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(required=True)
    record = sub.add_parser("capture")
    record.set_defaults(func=capture)
    for arg in (*DRIVERS, "server", "output"):
        record.add_argument(arg, type=Path)
    record.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
    record.add_argument("--block", type=int, choices=range(4), required=True)
    analyze = sub.add_parser("report")
    analyze.set_defaults(func=report)
    analyze.add_argument("output", type=Path)
    args = parser.parse_args()
    args.func(args)
