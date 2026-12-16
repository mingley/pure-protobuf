"""RX-10s fixed-rate streaming pilot. Use one stock executable in both roles."""
import argparse
import gzip
import hashlib
import itertools
import json
import os
from pathlib import Path
import resource
import select
import subprocess
import sys
import tempfile

sys.path.insert(0, "docs/evidence/rx-10r")
import screen
sys.path.pop(0)
from screen import require, wire


PIN = screen.CLIENT
STOCK = "5c5d9ca9ce0cbbfe48cbe386cd48ea3509bc80dcc05adeb2ca080a01cb803382"
PROBE = "1d9607f919d8f42db0cacbc6834877ce14ba205048b4cfc1f54b4eb94310fc48"
ARMS = ("base", "repeat", "tonic")
ORDERS = tuple(itertools.permutations(ARMS))
CASES = screen.CASES
CLIENT_CPUS, SERVER_CPUS = "0,1", "2,3"


def schedule():
    # Rotate the case order, and run all six permutations of each trio.
    for block in range(len(ORDERS)):
        for cell in screen.ORDER[block % len(screen.ORDER)]:
            depth, gap = CASES[cell]
            for arm in ORDERS[(block + cell) % len(ORDERS)]:
                yield [block, depth, gap, arm]


def commands(job, writes):
    _, _, gap, _ = job
    count = (128 if writes else 640) if not gap else (16 if writes else 64)
    rate = 50 if gap else 500
    _, peer, (server, client) = screen.commands(job, "fixed")
    client = [arg for arg in client if not arg.startswith(("--rate=", "--rpc-count="))]
    client += [f"--rpc-count={count}", f"--rate={rate}"]
    if writes:
        client.append(f"--trace-offers={count}")
    return count, rate, peer, [server, client]


def child_cpu():
    # RUSAGE_CHILDREN only gains CPU for a child when it has been reaped.
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return round(1e6 * (usage.ru_utime + usage.ru_stime))


def launch(binary, probe, job):
    n, _, _, cmds = commands(job, probe is not None)
    server, client = cmds
    env = dict(os.environ, TOKIO_WORKER_THREADS="2")
    with tempfile.TemporaryDirectory() as tmp, tempfile.TemporaryFile() as trace:
        se, fds = env, ()
        if probe:
            trace.truncate(wire.HEADER.size + (16*n+1024)*wire.CALL.size + (12*n+512)*wire.FRAME.size)
            fds = (trace.fileno(),)
            # Pin the server with taskset before enabling the guarded socket interposer.
            se = dict(env, RX10K_TRACE_FD=str(fds[0]))
        serve = ["taskset", "-c", SERVER_CPUS]
        if probe:
            serve += ["env", "LD_PRELOAD=" + str(probe)]
        before = child_cpu()
        with subprocess.Popen([*serve, binary, *server[1:]], env=se, cwd=tmp, pass_fds=fds,
                              stdout=subprocess.PIPE, text=True) as proc:
            try:
                require(select.select([proc.stdout], [], [], 10)[0], "readiness timeout")
                line = proc.stdout.readline()
                require(line.startswith("READY "), f"server readiness {line!r}")
                ready = dict(p.split("=", 1) for p in line.split()[1:])
                addr = ready.pop("addr")
                require(addr == "127.0.0.1:" + ready.pop("port"), "loopback only")
                result = subprocess.run(["taskset", "-c", CLIENT_CPUS, binary,
                                         *client[1:], "--server_addr=" + addr],
                                        cwd=tmp, env=env, timeout=30, stdout=subprocess.DEVNULL)
                after_client = child_cpu()
                require(proc.poll() is None, "server exited early")
            finally:
                screen.run.F["BENCH"]["stop"](proc)
        after_server = child_cpu()
        m = json.loads((Path(tmp)/"metrics.json").read_text())
        row = dict(job=job, commands=cmds, ready=ready, metrics=m, client_exit=result.returncode,
                   server_cpu_us=after_server-after_client, client_cpu_us=after_client-before)
        if probe:
            row["wire"] = screen.read(trace)
        return row


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def config(binary, probe):
    return dict(pin=PIN, stock=digest(binary), probe=digest(probe) if probe else None,
                client_cpus=CLIENT_CPUS, server_cpus=SERVER_CPUS, workers=2,
                mode="writes" if probe else "timing")


def capture(binary, probe, output, rebuild):
    require(not os.environ.get("LD_PRELOAD")
            and not any(k.startswith(("RX10", "RX_CLIENT_", "RX_STEPS")) for k in os.environ),
            "preexisting observer")
    require(set(range(4)) <= os.sched_getaffinity(0), "requires CPUs 0 through 3")
    cfg = config(binary, probe)
    if not rebuild:
        require(cfg["stock"] == STOCK and (not probe or cfg["probe"] == PROBE),
                "unexpected stock or probe hash. Use --rebuild only for a local reproduction")
    with gzip.open(output, "xt", compresslevel=3) as log:
        def emit(row):
            log.write(json.dumps(row, separators=(",", ":"), allow_nan=False)+"\n")
            log.flush()
        emit(dict(cfg, start=screen.run.compare.cpu()))
        for job in schedule():
            row = launch(binary, probe, job)
            emit(row)
            m = row["metrics"]
            print(*job, m["successful_rpcs"], "/", m["offered_rpcs"],
                  "rejected", m["queue_overflows"], "exit", row["client_exit"], flush=True)
        require(config(binary, probe) == cfg, "binary changed")
        emit(dict(end=screen.run.compare.cpu()))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("stock", type=Path)
    p.add_argument("--writes", type=Path, help="path to RX-10r's writes.so for a separate diagnostic")
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--rebuild", action="store_true", help="record different hashes from a local rebuild")
    a = p.parse_args()
    capture(a.stock.resolve(), a.writes.resolve() if a.writes else None, a.output, a.rebuild)
