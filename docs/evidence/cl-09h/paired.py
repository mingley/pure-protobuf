"""CL-09h. Capture or replay a short paired grpc-go unary screen on Linux."""
import argparse
from hashlib import file_digest
from itertools import product
import json
import math
import os
from pathlib import Path
import socket
from statistics import median
import subprocess
from tempfile import TemporaryDirectory
import time

CASES = list(product(("h2c", "tls"), ("pingpong", "saturated")))
VERSIONS = ("base", "candidate")
SMALL = "7afe579f96243b80a5f411a9664b4aca14a8e77252dbb7035794d4ec14174efa"
WINDOWS = {"time": (4, 2), "alloc": (2, 1)}
COSTS = ("client_cpu_us_per_call", "server_cpu_us_per_call", "p99_us", "client_rss_kb", "client_hwm_kb")
COUNTERS = ("client_allocs_per_call", "client_alloc_bytes_per_call", "allocs_per_call", "alloc_bytes_per_call")


def cpu_sets(server, client):
    """A multi-core server can leave headroom for a single pinned client."""
    ids = server.split(",") + [client]
    check(all(i.isascii() and i.isdecimal() and str(int(i)) == i for i in ids), "invalid CPU list")
    cpus = set(map(int, ids))
    check(len(ids) == len(cpus), "shared CPU")
    return cpus


def schedule(tonic=False, server_cores=1):
    for phase, (pairs, _) in WINDOWS.items():
        for rep in range(pairs):
            for n, (transport, load) in enumerate(CASES):
                for version in VERSIONS if (rep + n) % 2 == 0 else reversed(VERSIONS):
                    yield dict(impl="go", cores=str(server_cores), transport=transport, load=load, variant=version,
                               rep=str(rep + 1), **{"pass": phase, "client": (
                                   "tonic" if tonic and version == "base" else "pbrs")})


def check(ok, message):
    if not ok:
        raise ValueError(message)


def validate(row, tags):
    phase = tags["pass"]
    conns, depth = (1, 1) if tags["load"] == "pingpong" else (16, 8)
    expected = dict(tags, conns=conns, depth=depth, in_flight=conns * depth, threads=1, errors=0,
                    kind="unary", warmup=0.5, payload_bytes=54, framed_bytes_per_direction=59)
    check(all(row.get(k) == v and type(row[k]) is type(v) for k, v in expected.items()), f"bad row {tags}")
    check("client_thread" not in row and all((k in row) == (phase == "alloc") for k in COUNTERS),
          "wrong instrumentation")
    for k in ("seconds", "calls_per_s", *COSTS, *(COUNTERS if phase == "alloc" else ())):
        check(math.isfinite(row[k]) and row[k] > 0, f"bad {k}")
    calls, seconds = row["calls"], WINDOWS[phase][1]
    check(type(calls) is int and calls >= (10000 if phase == "time" else 1), "too few replies")
    check(seconds <= row["seconds"] <= seconds + 0.5, "wrong duration")
    check(math.isclose(row["calls_per_s"], calls / row["seconds"]), "inconsistent rate")
    for side, cpu in (("client", "loadgen_cpu_s"), ("server", "server_cpu_s")):
        check(math.isclose(row[side + "_cpu_us_per_call"], row[cpu] * 1e6 / calls), f"bad {side} CPU")
    check(0 < row["p50_us"] <= row["p99_us"] <= row["p999_us"], "inconsistent latency")


def sample(tags, files, cpus, tmp):
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        address = reserve.getsockname()
    addr = ["--addr", "%s:%d" % address]
    server = ["taskset", "-c", cpus[0], files["server-go"], *addr]
    client = [files[tags["variant"]], "--driver", tags["client"], *addr,
              "--msg", files["small.pb"], "--kind", "unary", "--threads", "1", "--warmup", "0.5",
              "--seconds", str(WINDOWS[tags["pass"]][1])]
    client += ["--conns", "1", "--depth", "1"] if tags["load"] == "pingpong" else [
        "--conns", "16", "--depth", "8"]
    if tags["transport"] == "tls":
        server += ["--tls-cert", files["server.crt"], "--tls-key", files["server.key"]]
        client += ["--tls-ca", files["ca.crt"]]
    server_env = os.environ.copy()
    if tags["pass"] == "alloc":
        server_env["BENCH_ALLOC_FILE"] = str(tmp / "server")
        client = ["env", "BENCH_ALLOC_FILE=" + str(tmp / "client"), "LD_PRELOAD=" + str(files["alloc-count.so"]), *client]
        client += ["--alloc-file", tmp / "server"]
    with subprocess.Popen(server, env=server_env) as peer:
        try:
            for _ in range(100):
                check(peer.poll() is None, "grpc-go exited")
                try:
                    with socket.create_connection(address, timeout=0.1):
                        break
                except OSError:
                    time.sleep(0.02)
            else:
                raise TimeoutError("grpc-go did not start")
            client += ["--server-pid", str(peer.pid)]
            for key, value in dict(tags, start=int(time.time())).items():
                if key == "client":
                    continue
                client += ["--tag", f"{key}={value}"]
            raw = subprocess.check_output(["taskset", "-c", cpus[1], *client], timeout=12)
            check(peer.poll() is None, "grpc-go exited")
            return raw
        finally:
            peer.terminate()


def hashes(files):
    result = {}
    for key, path in files.items():
        with path.open("rb") as f:
            result[key] = file_digest(f, "sha256").hexdigest()
    return result


def capture(out, clients, tonic=False):
    check(not any(k in os.environ for k in ("LD_PRELOAD", "BENCH_ALLOC_FILE", "GOMAXPROCS")), "clear inherited overrides")
    cpus = [os.getenv("SCPU", "1"), os.getenv("CCPU", "3")]
    allowed = cpu_sets(*cpus)
    check(allowed <= os.sched_getaffinity(0), "CPU outside permitted set")
    binary = Path(os.environ["GRPC_BENCH_ROOT"]).resolve() / "bin"
    files = dict(zip(VERSIONS, (p.resolve() for p in clients), strict=True))
    files["small.pb"] = Path(os.environ["SX_GRPC_DIR"]) / "codec/data/small.pb"
    files.update({k: binary / k for k in ("server-go", "alloc-count.so")})
    files.update({k: Path("pbrs-grpc/tests/tls_data") / k for k in ("server.crt", "server.key", "ca.crt")})
    inputs = hashes(files)
    check(inputs["small.pb"] == SMALL and (inputs["base"] == inputs["candidate"]) == tonic, "wrong inputs")
    out.mkdir()
    with (out / "rows.jsonl").open("xb") as stream:
        for tags in schedule(tonic, len(allowed) - 1):
            with TemporaryDirectory() as directory:
                raw = sample(tags, files, cpus, Path(directory))
            validate(json.loads(raw), tags)
            stream.write(raw.strip() + b"\n")
            stream.flush()
    check(inputs == hashes(files), "inputs changed during capture")
    meta = dict(tonic=tonic, sha256=inputs, server_cpu=cpus[0], client_cpu=cpus[1])
    (out / "inputs.json").write_text(json.dumps(meta, indent=2) + "\n")


def read(out, expected_tonic=None):
    meta = json.loads((out / "inputs.json").read_text())
    if expected_tonic is not None:
        check(meta.get("tonic", False) is expected_tonic, "wrong comparison")
    pins = meta["sha256"]
    check(pins["small.pb"] == SMALL and (pins["base"] == pins["candidate"]) == meta.get("tonic", False), "wrong inputs")
    cores = len(cpu_sets(meta["server_cpu"], meta["client_cpu"])) - 1
    data = {}
    rows = [json.loads(line) for line in (out / "rows.jsonl").read_text().splitlines()]
    for row, tags in zip(rows, schedule(meta.get("tonic", False), cores), strict=True):
        validate(row, tags)
        key = (row["transport"], row["load"], row["pass"], row["variant"])
        data.setdefault(key, []).append(row)
    return data


def replay(out):
    data = read(out)
    print(sum(map(len, data.values())), "rows, 0 errors. Paired ratios above 1 favor candidate.")
    print("Transport Load Metric Base-median Candidate-median Paired-median Repeats")
    for case in CASES:
        for phase, fields in (("time", ("calls_per_s", *COSTS)), ("alloc", COUNTERS)):
            for field in fields:
                a, b = ([r[field] for r in data[*case, phase, v]] for v in VERSIONS)
                ratios = [y/x if field == "calls_per_s" else x/y for x, y in zip(a, b, strict=True)]
                print(*case, field, f"{median(a):.3f} {median(b):.3f} {median(ratios):.4f}",
                      *(f"{v:.4f}" for v in ratios))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--capture", type=Path, nargs=2, metavar=("BASE", "CANDIDATE"))
    parser.add_argument("--tonic", type=Path, help="compare drivers in the same generated client binary")
    args = parser.parse_args()
    if args.tonic and args.capture:
        parser.error("choose one capture mode")
    if args.tonic:
        capture(args.out, [args.tonic] * 2, tonic=True)
    if args.capture:
        capture(args.out, args.capture)
    replay(args.out)
