"""Short RX-10v loopback control. Run from the repository root with Python 3.11+."""
import argparse
from collections import Counter, defaultdict
import gzip
import json
import os
from pathlib import Path
import re
import select
from statistics import median
import subprocess
import sys
import tempfile
from time import monotonic_ns
import tomllib

sys.path.insert(0, "docs/evidence/rx-10s")
import fixed as f
from fixed import require
import replay
sys.path.pop(0)

PIN = "5b2f3166c91e3dd7dfc3a84182ac2d49013ee584"
LOCK = "1b13241d594059a6da5ba4263cb3b4d2d34a3e21db108848ebb2796e0cdd1b70"
VERSIONS = dict(tokio="1.53.1", tonic="0.14.6", prost="0.14.4")
FLAG = "PBRS_RX10V_EVENT_INTERVAL"
ARMS = (("native", 61), ("native", 16), ("tonic", 61), ("tonic", 16))
BODY = dict(payload_pattern="noise", payload_validation="full-body", payload_seed=7,
            payload_request_bytes=1024, payload_response_bytes=1024)
TOTALS = ("scheduled", "offered", "ok", "rejected", "failed", "missing", "unfinished", "timeouts")


def schedule():
    # Williams design from RX-10r. Each arm occupies each position once per cell.
    for block, order in enumerate(f.screen.ORDER):
        for case in order:
            for arm in f.screen.ORDER[(block + case) % 4]:
                yield [block, *f.CASES[case], *ARMS[arm]]


def commands(job, closed=False):
    if closed:
        n, _, cmds = f.screen.commands(job[:4], "closed")
        return n, None, cmds
    # RX-10s short counts and production cadence, with both observers off.
    n, rate, _, cmds = f.commands(job[:4], True)
    cmds[1].remove(f"--trace-offers={n}")
    return n, rate, cmds


def header(sha, closed=False):
    require(re.fullmatch("[0-9a-f]{64}", sha), "bad binary SHA-256")
    return dict(pin=PIN, rpc_bench_lock=LOCK, versions=VERSIONS, binary_sha256=sha,
                mode="closed" if closed else "constant", workers=2, client_cpus=f.CLIENT_CPUS, server_cpus=f.SERVER_CPUS)


def verify_lock():
    lock = Path("rpc-bench/Cargo.lock")
    packages = tomllib.loads(lock.read_text())["package"]
    require(f.digest(lock) == LOCK and all([p["version"] for p in packages if p["name"] == name]
                                          == [version] for name, version in VERSIONS.items()),
            "use the pinned rpc-bench workspace and lockfile")


def launch(binary, job, closed=False):
    _, _, cmds = commands(job, closed)
    server, client = cmds
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    server_env = dict(env, **{FLAG: "16"}) if job[-1] == 16 else env
    with tempfile.TemporaryDirectory() as tmp:
        before = f.child_cpu()
        start = monotonic_ns()
        with subprocess.Popen(["taskset", "-c", f.SERVER_CPUS, binary, *server[1:]], cwd=tmp,
                              env=server_env, stdout=subprocess.PIPE, text=True) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], "readiness timeout")
                line = proc.stdout.readline()
                require(line.startswith("READY "), f"server readiness {line!r}")
                ready = dict(token.split("=", 1) for token in line.split()[1:])
                addr = ready.pop("addr")
                require(addr == "127.0.0.1:" + ready.pop("port"), "non-loopback endpoint")
                require(ready.get("event_interval") == str(job[-1]), "unexpected server interval")
                client_start = monotonic_ns()
                result = subprocess.run(["taskset", "-c", f.CLIENT_CPUS, binary, *client[1:],
                                         "--server_addr=" + addr], cwd=tmp, env=env,
                                        timeout=30, stdout=subprocess.DEVNULL)
                client_end = monotonic_ns()
                after_client = f.child_cpu()
                require(proc.poll() is None, "server exited early")
            finally:
                f.screen.run.F["BENCH"]["stop"](proc)
        return dict(job=job, commands=cmds, ready=ready, client_exit=result.returncode,
                    clocks_ns=[start, client_start, client_end, monotonic_ns()],
                    client_cpu_us=after_client-before, server_cpu_us=f.child_cpu()-after_client,
                    metrics=json.loads((Path(tmp)/"metrics.json").read_text()))


def capture(binary, path, closed=False):
    verify_lock()
    require(not os.environ.get("LD_PRELOAD") and FLAG not in os.environ and not any(
        key.startswith(("RX10", "RX_CLIENT_", "RX_STEPS")) for key in os.environ), "observer or interval set")
    require(set(range(4)) <= os.sched_getaffinity(0), "requires CPUs 0 through 3")
    sha = f.digest(binary)
    with gzip.open(path, "xt", compresslevel=3) as log:
        def emit(row):
            print(json.dumps(row, separators=(",", ":"), allow_nan=False), file=log, flush=True)
        emit(dict(header(sha, closed), start=f.screen.run.compare.cpu()))
        for job in schedule():
            row = launch(binary, job, closed)
            emit(row)
            print(*job, row["metrics"]["successful_rpcs"], "/", row["metrics"]["offered_rpcs"], flush=True)
        require(sha == f.digest(binary), "binary changed")
        emit(dict(end=f.screen.run.compare.cpu()))


def natural(x):
    return type(x) is int and x >= 0


def distributions(m, n):
    for key in (replay.FIRST, replay.DONE, replay.SERVICE):
        d = m[key]
        require(natural(d["histogram"]["total_count"]) and
                all(natural(d[q+"_nanos"]) for q in ("min", "p50", "p99", "max")), "integer histogram")
        replay.distribution(m, key, n)
        require(all(d[q] <= m[replay.DONE][q] for q in ("p50_nanos", "p99_nanos", "max_nanos")),
                "response or service after completion")


def check(row, job, previous=0, closed=False):
    n, rate, cmds = commands(job, closed)
    _, depth, gap, peer, interval = job
    require(row["job"] == job and all(type(a) is type(b) for a, b in zip(row["job"], job))
            and row["commands"] == cmds, "workload or order")
    ready, m = row["ready"], row["metrics"]
    expected = dict(transport=peer, compression="identity", response_channel_depth=str(depth),
                    event_interval=str(interval), **{k: str(v) for k, v in BODY.items()})
    if gap:
        expected["reply_gap_ms"] = str(gap)
    require(ready == expected and BODY.items() <= m.items(), "server or payload")
    require(not {"wire", "raw"}.intersection(row) and "offer_trace" not in m, "observer present")
    require(all(natural(row[k]) and row[k] for k in replay.COSTS), "child CPU")
    start, begin, end, stop = row["clocks_ns"]
    require(all(map(natural, row["clocks_ns"])) and previous <= start < begin < end < stop
            and end-begin >= m["duration_nanos"], "overlap or invalid timing")
    if closed:
        # Use the existing closed-loop workload and validation. This records
        # achieved rates, never a comparison under equal offered load.
        require(natural(m["duration_nanos"]) and "first_unoffered_ns" not in m
                and m["scheduling_lag_nanos"] == dict(p50=0, p99=0, max=0)
                and all(map(natural, m["scheduling_lag_nanos"].values()))
                and all(natural(m[k]) and m[k] == n for k in (
                    "offered_rpcs", "attempted_rpcs", "dispatched_rpcs", "successful_rpcs",
                    "completed_rpcs", "first_response_samples"))
                and all(natural(m[k]) and m[k] == 0 for k in (
                    "failed_rpcs", "unstarted_rpcs", "unfinished_rpcs", "queue_overflows", "timeouts"))
                and m["status_errors"] == {}, "unexpected closed-loop population")
        distributions(m, n)
        normalized = dict(row, job=job[:4], metrics=f.screen.compact(dict(m), "closed"))
        stats = f.screen.check(normalized, job[:4], "closed")
        return dict(stats, ok=n, **{k: row[k]/n for k in replay.COSTS})
    lag = m["scheduling_lag_nanos"]
    require(all(natural(lag[k]) for k in ("p50", "p99", "max")) and natural(m.get("first_unoffered_ns", 0)),
            "noninteger scheduling data")
    complete = replay.check_counts(row, n, rate)
    ok, sent = m["successful_rpcs"], m["dispatched_rpcs"]
    require(ok <= m["first_response_samples"] <= sent
            and m["status_errors"].get("UNFINISHED", 0) == m["unfinished_rpcs"], "outcome accounting")
    out = dict(complete=complete, scheduled=n, offered=m["offered_rpcs"], ok=ok,
               missing=n-m["offered_rpcs"], rejected=m["queue_overflows"], failed=m["failed_rpcs"],
               unfinished=m["unfinished_rpcs"], timeouts=m["timeouts"], statuses=m["status_errors"])
    if not complete:
        return out
    distributions(m, n)
    p50 = m[replay.DONE]["p50_nanos"]
    out.update(qps=m["throughput_qps"], first_us=m[replay.FIRST]["p99_nanos"]/1000,
               final_us=m[replay.DONE]["p99_nanos"]/1000, max_lag_us=lag["max"]/1000,
               **{k: row[k]/n for k in replay.COSTS},
               **{"within_"+k: lag[k]*10 <= p50 for k in ("p50", "p99", "max")})
    return out


def load(path, expected_sha=None, closed=False, previous=0):
    cells = defaultdict(lambda: defaultdict(list))
    with gzip.open(path, "rt") as log:
        cfg = json.loads(next(log))
        start = cfg.pop("start")
        require(cfg == header(expected_sha or cfg["binary_sha256"], closed), "binary or configuration drift")
        for job in schedule():
            row = json.loads(next(log))
            cells[tuple(job[1:3])][tuple(job[3:])].append(check(row, job, previous, closed))
            previous = row["clocks_ns"][-1]
        end = json.loads(next(log))["end"]
        require(not log.read() and all(natural(start[k]) and natural(end[k]) and start[k] <= end[k]
                                       for k in ("nr_throttled", "throttled_usec")), "footer or CPU counters")
    return cells, end["nr_throttled"]-start["nr_throttled"], end["throttled_usec"]-start["throttled_usec"]


def summarize(rows):
    errors = Counter()
    for row in rows:
        errors.update(row["statuses"])
    print(*(f"{k}={sum(r[k] for r in rows)}" for k in TOTALS), "statuses", dict(errors))
    full = [r for r in rows if r["complete"]]
    print("complete", len(full), "/", len(rows), "within lag budget (p50/p99/max) among complete",
          *(sum(r["within_"+k] for r in full) for k in ("p50", "p99", "max")))


def closed_report(path, sha=None):
    cells, throttles, usec = load(path, sha, True)
    print("Closed loop only. Throttles and microseconds", throttles, usec)
    print("slots gap_ms server interval calls qps first_p99_us final_p99_us client_us server_us")
    for (slots, gap), arms in sorted(cells.items()):
        for arm in ARMS:
            rows = arms[arm]
            print(slots, gap, *arm, sum(r["ok"] for r in rows),
                  *(f"{median(r[k] for r in rows):.3f}" for k in ("qps", "first", "done", *replay.COSTS)))


def eligible(arms, throttles, usec):
    return (not (throttles or usec)
            and all(r["complete"] and r["within_max"] for rows in arms.values() for r in rows)
            and all(max(rates) <= 1.02 * min(rates)
                    for group in zip(*arms.values(), strict=True)
                    for rates in [[r["qps"] for r in group]]))


def report(path, sha=None):
    cells, throttles, usec = load(path, sha)
    print("Development only. Process CPU includes startup and shutdown. No capacity inference.")
    print("nr_throttled", throttles, "throttled_usec", usec)
    summarize([row for arms in cells.values() for rows in arms.values() for row in rows])
    for shape in f.CASES:
        arms = cells[shape]
        print("slots / gap ms", *shape)
        rows = [row for group in arms.values() for row in group]
        summarize(rows)
        valid = eligible(arms, throttles, usec)
        for arm in ARMS:
            group = arms[arm]
            if not all(r["complete"] for r in group):
                print(*arm, "incomplete")
                summarize(group)
                continue
            print(*arm, "on time", sum(r["within_max"] for r in group), "/ 4; diagnostic medians",
                  *(f"{k}={median(r[k] for r in group):.3f}"
                    for k in ("qps", "first_us", "final_us", *replay.COSTS, "max_lag_us")))
        print("Pilot checks passed" if valid else "HOLD admission, scheduling, CPU quota or rate mismatch")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=Path, help="required for capture, optional hash check on replay")
    modes = p.add_mutually_exclusive_group(required=True)
    modes.add_argument("--output", type=Path)
    modes.add_argument("--report", type=Path)
    p.add_argument("--closed", action="store_true", help="closed-loop diagnostic at achieved rates")
    a = p.parse_args()
    if a.output:
        if not a.binary:
            p.error("capture requires --binary")
        capture(a.binary.resolve(), a.output, a.closed)
    replay_report = closed_report if a.closed else report
    replay_report(a.output or a.report, f.digest(a.binary) if a.binary else None)
