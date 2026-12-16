"""SV-09d server cost probe. Fixed client, one new connection per process pair."""
import argparse
import json
import re
import resource
import select
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def run(args, role, route, cap, op, n, repeat):
    exe = ROOT / role / ("count" if args.mode == "count" else "time")
    cmd = ["taskset", "-c", args.server]
    if args.mode == "cg":
        sample = ROOT / f"{role}-{route}-{op}-{cap}-{n}-{repeat}.cg"
        sample.unlink(missing_ok=True)
        cmd += [
            "valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
            "--toggle-collect=*prep_srv::serve", f"--callgrind-out-file={sample}",
        ]
    cmd += [str(exe), "serve", str(args.stack_size), str(cap), route]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stdin=subprocess.PIPE, text=True) as p:
        try:
            assert select.select([p.stdout], [], [], 45)[0], ("server startup timeout", cmd)
            addr = p.stdout.readline().strip()
            assert re.fullmatch(r"127\.0\.0\.1:[0-9]+", addr), (cmd, addr)
            client = subprocess.check_output(
                ["taskset", "-c", args.client, str(ROOT / "base" / "time"),
                 "client", addr, op, str(n), "1024", str(cap)],
                timeout=90, text=True,
            )
            server, _ = p.communicate(input="\n", timeout=30)
            assert p.returncode == 0, (cmd, p.returncode)
        finally:
            if p.poll() is None:
                p.kill()
    calls, size, alloc, requested, _ = map(int, server.split())
    cn, _, _, total, _ = map(int, client.split())
    assert calls == n + 8 and cn == n and total > 0 and size > 0, (server, client)
    row = dict(mode=args.mode, role=role, dispatch=route, op=op, width=1024,
               timeout_us=cap, calls=calls, future=size, stack_size=args.stack_size,
               repetition=repeat, client_cpu=args.client, server_cpu=args.server)
    if args.mode == "count":
        assert alloc > 0 and requested > 0
        row.update(alloc=alloc, alloc_bytes=requested)
    else:
        assert alloc == requested == 0
    if args.mode == "cg":
        data = sample.read_text()
        assert "events: Ir" in data and "::serve" in data, "wrong Callgrind scope"
        ir = int(re.search(r"^summary: (\d+)", data, re.M)[1])
        assert ir > 0, "no prep_srv::serve samples"
        row.update(ir=ir)
        if not args.keep:
            sample.unlink()
    print(json.dumps(row), flush=True)


if __name__ == "__main__":
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    p = argparse.ArgumentParser()
    p.add_argument("mode", choices=["count", "cg", "check"])
    p.add_argument("role", nargs="+")
    p.add_argument("--client", default="2")
    p.add_argument("--server", default="2")
    p.add_argument("--stack-size", type=int, default=262144)
    p.add_argument("--rep", type=int, default=1)
    p.add_argument("--offset", type=int, default=0)
    p.add_argument("--n", type=int, nargs="+", default=[32, 128])
    p.add_argument("--op", nargs="+", default=["burst", "tight", "unary"],
                   choices=["burst", "tight", "unary"])
    p.add_argument("--dispatch", nargs="+", default=["single"], choices=["single", "router"])
    p.add_argument("--timeout-us", type=int, nargs="+", default=[0, 5000000])
    p.add_argument("--keep", action="store_true")
    args = p.parse_args()
    assert args.offset >= 0 and args.rep >= 1 and all(n > 0 for n in args.n)
    for r in range(args.offset, args.offset + args.rep):
        for route in args.dispatch:
            for op in args.op:
                for cap in args.timeout_us:
                    for n in args.n:
                        for role in args.role if r % 2 == 0 else args.role[::-1]:
                            run(args, role, route, cap, op, n, r)
