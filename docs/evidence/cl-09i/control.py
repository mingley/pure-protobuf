"""One persistent grpc-go peer, matched TLS unary calls, both drivers in both CL-09i executables."""
import argparse
import json
import os
from pathlib import Path
from runpy import run_path
import socket
from statistics import median
import subprocess
import time

EVIDENCE = Path("docs/evidence")
P = run_path(str(EVIDENCE / "cl-09h/paired.py"))
check, validate, hashes = P["check"], P["validate"], P["hashes"]
PINS = json.loads((EVIDENCE / "cl-09i/both/inputs.json").read_text())["sha256"]
PINS.pop("alloc-count.so")
METHOD = "/bench.Bench/Unary"
ARMS = {"A": ("base", "pbrs"), "B": ("candidate", "pbrs"),
        "C": ("candidate", "tonic"), "D": ("base", "tonic")}
# Every arm occupies every position and follows every other arm once within blocks.
ORDERS = ("ABCD", "BDAC", "DCBA", "CADB")
METRICS = ("calls_per_s", "p50_us", "p99_us", "client_cpu_us_per_call",
           "server_cpu_us_per_call", "loadgen_cpu_s", "server_cpu_s")


def schedule():
    for block, order in enumerate(ORDERS, 1):
        for position, arm in enumerate(order, 1):
            binary, driver = ARMS[arm]
            yield {"impl": "go", "cores": "3", "transport": "tls", "load": "pingpong",
                   "variant": binary, "client": driver, "rep": str(block), "pass": "time",
                   "arm": arm, "position": str(position)}


def inputs(clients, rebuilt):
    check(not any(k in os.environ for k in ("LD_PRELOAD", "BENCH_ALLOC_FILE", "GOMAXPROCS")),
          "clear inherited overrides")
    server, client = os.getenv("SCPU", "0,1,2"), os.getenv("CCPU", "3")
    mask = P["cpu_sets"](server, client)
    check(len(mask) == 4 and mask <= os.sched_getaffinity(0), "need 3 server CPUs and 1 client CPU")
    files = dict(zip(("base", "candidate"), (p.resolve() for p in clients), strict=True))
    files["server-go"] = Path(os.environ["GRPC_BENCH_ROOT"]) / "bin/server-go"
    files["small.pb"] = Path(os.environ["SX_GRPC_DIR"]) / "codec/data/small.pb"
    files.update({k: Path("pbrs-grpc/tests/tls_data") / k for k in ("ca.crt", "server.crt", "server.key")})
    pins = hashes(files)
    verify_pins(pins, rebuilt)
    for key in ("base", "candidate", "server-go"):
        check(os.access(files[key], os.X_OK), f"{key} is not executable")
    for key in ("base", "candidate"):
        check(METHOD.encode() in files[key].read_bytes(), f"{key} missing unary method")
    return files, dict(sha256=pins, server_cpu=server, client_cpu=client, method=METHOD, orders=ORDERS)


def throttles():
    path = Path("/sys/fs/cgroup/cpu.stat")
    if path.exists():
        return int(dict(line.split() for line in path.read_text().splitlines()).get("nr_throttled", -1))
    return -1


def command(files, meta, tags):
    argv = ["taskset", "-c", meta["client_cpu"], files[tags["variant"]],
            "--driver", tags["client"], "--addr", meta["endpoint"], "--tls-ca", files["ca.crt"],
            "--msg", files["small.pb"], "--kind", "unary", "--threads", "1", "--conns", "1",
            "--depth", "1", "--warmup", "0.5", "--seconds", "2", "--server-pid", meta["peer"]]
    for key, value in tags.items():
        if key != "client":
            argv += ["--tag", f"{key}={value}"]
    return argv


def capture(out, files, meta):
    out.mkdir()
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        addr = reserve.getsockname()
    meta.update(endpoint="%s:%d" % addr, before=throttles())
    argv = ["taskset", "-c", meta["server_cpu"], files["server-go"], "--addr", meta["endpoint"],
            "--tls-cert", files["server.crt"], "--tls-key", files["server.key"]]
    with subprocess.Popen(argv) as peer:
        meta.update(peer=str(peer.pid))
        try:
            for _ in range(100):
                check(peer.poll() is None, "peer exited")
                try:
                    with socket.create_connection(addr, timeout=0.1):
                        break
                except OSError:
                    time.sleep(0.02)
            else:
                raise TimeoutError("grpc-go did not start")
            check(os.sched_getaffinity(peer.pid) == set(map(int, meta["server_cpu"].split(","))),
                  "wrong server affinity")
            with (out / "rows.jsonl").open("xb") as sink:
                for tags in schedule():
                    tags.update(peer=meta["peer"], endpoint=meta["endpoint"], start=str(int(time.time())))
                    raw = subprocess.check_output(command(files, meta, tags), timeout=12)
                    sink.write(raw.strip() + b"\n")
                    sink.flush()
                    check(peer.poll() is None, "peer exited")
                    validate(json.loads(raw), tags)
        finally:
            peer.terminate()
    meta.update(after=throttles())
    check(hashes(files) == meta["sha256"], "inputs changed during capture")
    (out / "inputs.json").write_text(json.dumps(meta, indent=2) + "\n")


def verify_pins(pins, rebuilt):
    # Paths affect the linked clients. Never silently mix different builds.
    binaries = {"base", "candidate", "server-go"} if rebuilt else set()
    check(set(pins) == set(PINS) and pins["base"] != pins["candidate"] and
          all(k in binaries or v == PINS[k] for k, v in pins.items()), "unexpected CL-09i inputs")


def replay(out, rebuilt=False):
    meta = json.loads((out / "inputs.json").read_text())
    verify_pins(meta["sha256"], rebuilt)
    check(meta["method"] == METHOD and meta["orders"] == list(ORDERS),
          "wrong binary, fixture, path or schedule")
    check(len(P["cpu_sets"](meta["server_cpu"], meta["client_cpu"])) == 4, "wrong core count")
    rows = [json.loads(line) for line in (out / "rows.jsonl").read_text().splitlines()]
    blocks = []
    for row, tags in zip(rows, schedule(), strict=True):
        validate(row, dict(tags, peer=meta["peer"], endpoint=meta["endpoint"]))
        if tags["position"] == "1":
            blocks.append({})
        blocks[-1][tags["arm"]] = row
    print(sum(row["calls"] for row in rows), "verified calls, zero errors, cgroup throttle counts",
          meta["before"], "->", meta["after"])
    print("metric   base-native candidate-native candidate-tonic base-tonic",
          "  candidate/base (native tonic)   ratio-of-ratios   block ratios")
    for key in METRICS:
        values = [median(b[a][key] for b in blocks) for a in ARMS]
        native = [b["B"][key] / b["A"][key] for b in blocks]
        tonic = [b["C"][key] / b["D"][key] for b in blocks]
        control = [x / y for x, y in zip(native, tonic, strict=True)]
        print(key, *(f"{v:.4f}" for v in (*values, median(native), median(tonic), median(control), *control)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--capture", type=Path, nargs=2, metavar=("BASE", "CANDIDATE"))
    parser.add_argument("--check", action="store_true", help="verify capture inputs without executing binaries")
    parser.add_argument("--rebuilt", action="store_true", help="allow new binary hashes for a local repeat")
    args = parser.parse_args()
    if args.capture:
        files, meta = inputs(args.capture, args.rebuilt)
        if args.check:
            print("Checked inputs, method, affinity and overrides.", *ORDERS)
            raise SystemExit()
        capture(args.out, files, meta)
    elif args.check:
        parser.error("--check needs --capture")
    replay(args.out, args.rebuilt)
