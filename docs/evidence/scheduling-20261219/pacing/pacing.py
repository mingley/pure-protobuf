"""SB-27x. Reuse the timerfd workload and include retired dispatcher threads in CPU totals."""
import argparse
import gzip
import hashlib
import json
import os
import resource
import shlex
import subprocess
import time
from pathlib import Path
from runpy import run_path
from statistics import median
from tempfile import TemporaryDirectory

BASE = Path("docs/evidence/upload-20261219/timer/timer.py")
TIMER = run_path(str(BASE))
DRIVERS = ("before", "dispatch")


def plan(block, masks):
    for cell in TIMER["plan"](block, masks):
        if cell["driver"] == "timer":
            cell["driver"] = "dispatch"
        yield cell


def record(run, paths, slow, work, cell):
    usage = {}

    def rpc(*args, **kwargs):
        result = run(*args, **kwargs)
        usage.update(result["client_rusage"])
        return result

    before = TIMER["throttles"]()
    a = resource.getrusage(resource.RUSAGE_CHILDREN)
    result = TIMER["measure"](rpc, paths, slow, work, cell)
    b = resource.getrusage(resource.RUSAGE_CHILDREN)
    after = TIMER["throttles"]()
    total = dict(user_us=round((b.ru_utime - a.ru_utime) * 1e6),
                 system_us=round((b.ru_stime - a.ru_stime) * 1e6),
                 voluntary=b.ru_nvcsw - a.ru_nvcsw, involuntary=b.ru_nivcsw - a.ru_nivcsw)
    result["throttles"] = None if None in (before, after) else after - before
    result["children_rusage"] = total
    result["client_rusage"] = usage if cell["server"] else total
    result["client_proc_s"] = result.pop("client_cpu_s", None)
    result["server_proc_s"] = result.pop("server_cpu_s")
    return result


def validate(cell, result):
    client, total = result["client_rusage"], result["children_rusage"]
    if any(client[k] < 0 or total[k] < client[k] for k in client):
        raise ValueError(f"invalid child CPU counters in {cell}")
    cpu = client["user_us"] + client["system_us"]
    combined = total["user_us"] + total["system_us"]
    row = TIMER["sample"](cell, dict(result, client_cpu_s=cpu / 1e6,
                          server_cpu_s=(combined - cpu) / 1e6 if cell["server"] else None,
                          children_cpu_s=combined / 1e6, voluntary=total["voluntary"],
                          involuntary=total["involuntary"]))
    metrics = result["metrics"]
    # The unmodified client has no explicit start count. Every admitted call
    # completed in valid cells, so each one necessarily started exactly once.
    starts = row["completed"]
    pending = metrics.get("pending_handoffs")
    if cell["driver"] == "dispatch":
        if not (metrics.get("task_starts") == starts and type(pending) is int
                and 0 <= pending <= starts and (cell["server"] or pending == 0)):
            raise ValueError(f"invalid first polls in {cell}")
    elif pending is not None or "task_starts" in metrics:
        raise ValueError(f"unexpected dispatch client in {cell}")
    if cell["gap_ms"] and not row["rejected"]:
        raise ValueError(f"slow positive control failed in {cell}")
    return dict(row, task_starts=starts, pending_handoffs=pending,
                client_voluntary=client["voluntary"], client_involuntary=client["involuntary"])


def identify(args):
    paths = {k: getattr(args, k).resolve(strict=True) for k in DRIVERS}
    hashes = {k: hashlib.sha256(p.read_bytes()).hexdigest()
              for k, p in dict(paths, harness=TIMER["DRIVER"], workload=BASE).items()}
    if hashes["before"] == hashes["dispatch"]:
        raise ValueError("provide distinct unmodified and dispatcher binaries")
    paths["server"] = paths["before"]
    if set(args.cpus[0].split(",")) & set(args.cpus[1].split(",")):
        raise ValueError("client and server masks must be disjoint")
    return paths, dict(cpus=args.cpus, sha256=hashes)


def probe(binary, mask, driver):
    cmd = ["taskset", "-c", mask, binary, "load-control", "--distribution=constant",
           "--rate=3250", "--rpc-count=1024", "--max-in-flight=128", "--duration-secs=60"]
    threads = []
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          env=dict(os.environ, TOKIO_WORKER_THREADS="2")) as proc:
        try:
            stop = time.monotonic() + 3
            while proc.poll() is None and time.monotonic() < stop:
                try:
                    threads = [dict(name=(t / "comm").read_text().strip(),
                                    cpus=sorted(os.sched_getaffinity(int(t.name))))
                               for t in (Path("/proc") / str(proc.pid) / "task").iterdir()]
                except (FileNotFoundError, ProcessLookupError):
                    continue
                names = [t["name"] for t in threads]
                if names.count("tokio-rt-worker") == 2 and (
                        driver == "before" or "offer-dispatch" in names):
                    break
                time.sleep(.005)
            stdout, stderr = proc.communicate(timeout=5)
        finally:
            if proc.poll() is None:
                proc.kill()
    if not stdout:
        raise RuntimeError(stderr.decode())
    return dict(mask=mask, driver=driver, threads=threads, metrics=json.loads(stdout),
                exit=proc.returncode)


def verify_probes(check):
    expected = [(m, d) for m in check["identity"]["cpus"] for d in DRIVERS]
    for (mask, driver), row in zip(expected, check["probes"], strict=True):
        names = [t["name"] for t in row["threads"]]
        cpus = sorted(map(int, mask.split(",")))
        m = row["metrics"]
        complete = m["completed_tasks"]
        rejected = m["rejected_tasks"]
        direct = driver == "dispatch"
        if not (mask == row["mask"] and driver == row["driver"]
                and all(t["cpus"] == cpus for t in row["threads"])
                and names.count("tokio-rt-worker") == 2
                and names.count("offer-dispatch") == int(direct)
                and 1024 == m["requested_tasks"] == m["offered_tasks"] == complete + rejected
                and complete == m["dispatched_tasks"] and row["exit"] == int(rejected > 0)
                and m["unfinished_tasks"] == m["failed_tasks"] == 0
                and m["first_unoffered_ns"] is None
                and m.get("task_starts") == (complete if direct else None)
                and m.get("pending_handoffs") == (0 if direct else None)):
            raise ValueError(f"dispatcher or affinity preflight failed for {mask} {driver}")


def preflight(args):
    paths, identity = identify(args)
    probes = [probe(paths[d], mask, d) for mask in args.cpus for d in DRIVERS]
    check = dict(identity=identity, cpu_max=Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
                 probes=probes)
    verify_probes(check)
    args.output.mkdir(parents=True, exist_ok=True)
    with (args.output / "preflight.json").open("x") as f:
        print(json.dumps(check, indent=2), file=f)


def capture(args):
    out = args.output.resolve()
    paths, identity = identify(args)
    check = json.loads((out / "preflight.json").read_text())
    verify_probes(check)
    if identity != check["identity"]:
        raise ValueError("different executable, driver or CPU mask since preflight")
    run = run_path(str(TIMER["DRIVER"]))["run_cell"]
    with TemporaryDirectory(dir=out) as scratch, gzip.open(out / f"block{args.block}.jsonl.gz", "xt") as f:
        slow = Path(scratch) / "slow"
        command = shlex.quote(str(paths["server"]))
        slow.write_text(f'#!/bin/sh\nexec {command} "$@" --reply-gap-ms={TIMER["GAP"]}\n')
        slow.chmod(0o700)
        print(json.dumps(identity), file=f)
        for i, cell in enumerate(plan(args.block, args.cpus)):
            result = record(run, paths, slow, Path(scratch) / str(i), cell)
            print(json.dumps([cell, result], separators=(",", ":")), file=f)
            f.flush()
            validate(cell, result)
        if identify(args)[1] != identity:
            raise ValueError("executable or driver changed during capture")


def report(args):
    check = json.loads((args.output / "preflight.json").read_text())
    verify_probes(check)
    rows, groups, header = [], {}, check["identity"]
    for block in range(4):
        with gzip.open(args.output / f"block{block}.jsonl.gz", "rt") as f:
            meta = json.loads(next(f))
            if header != meta or meta["sha256"]["workload"] != hashlib.sha256(BASE.read_bytes()).hexdigest():
                raise ValueError("workload, binaries or masks changed")
            for expected, line in zip(plan(block, meta["cpus"]), f, strict=True):
                cell, result = json.loads(line)
                if cell != expected:
                    raise ValueError(f"unexpected schedule, expected {expected}")
                row = validate(cell, result)
                rows.append(row)
                key = tuple(row[k] for k in ("rate", "client", "server", "gap_ms"))
                groups.setdefault(key, {}).setdefault(block, {})[row["driver"]] = row

    summary = []
    for (rate, client, server, gap), blocks in sorted(groups.items()):
        complete = [pair for pair in blocks.values() if all(x["e2e_p50_ns"] for x in pair.values())]
        for driver in DRIVERS:
            runs = [pair[driver] for pair in blocks.values()]
            item = dict(rate=rate, client=client, server=server, gap_ms=gap, driver=driver,
                        complete=sum(r["exit"] == 0 for r in runs), paired_rpc=len(complete))
            item["full_lag_pass"] = sum(r["median_lag_pass"] == 1 for r in runs) if server else None
            for k in ("offered", "rejected", "task_starts", "completed", "pending_handoffs"):
                item[k] = sum(r[k] for r in runs) if runs[0][k] is not None else None
            for k in ("lag_p50_ns", "lag_p99_ns", "client_cpu_s", "server_cpu_s",
                      "client_voluntary", "client_involuntary"):
                item[k] = round(median(r[k] for r in runs), 7) if runs[0][k] is not None else None
            for k in ("first_p50_ns", "first_p99_ns", "service_p50_ns", "service_p99_ns",
                      "e2e_p50_ns", "e2e_p99_ns"):
                item[k] = median(pair[driver][k] for pair in complete) if complete else None
            summary.append(item)
    TIMER["write_csv"](args.output / "samples.csv", rows)
    TIMER["write_csv"](args.output / "summary.csv", summary)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(required=True)
    for command in (preflight, capture):
        test = sub.add_parser(command.__name__)
        test.set_defaults(func=command)
        for arg in (*DRIVERS, "output"):
            test.add_argument(arg, type=Path)
        test.add_argument("--cpus", nargs=2, default=["1,2", "3,4"])
        if command is capture:
            test.add_argument("--block", type=int, choices=range(4), required=True)
    replay = sub.add_parser("report")
    replay.set_defaults(func=report)
    replay.add_argument("output", type=Path)
    args = parser.parse_args()
    args.func(args)
