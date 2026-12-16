"""Measure complete RPCs with an unchanged client and isolated server processes."""
import argparse
import json
import re
import resource
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def run(args, role, op, n, width, repeat):
    mode = args.mode
    binary = ROOT / role / ("count" if mode == "count" else "time")
    cmd = ["taskset", "-c", args.server]
    prefix = ROOT / f"{role}-{op}-{n}-{width}-{repeat}"
    if mode in ("cg", "profile"):
        cg = prefix.with_suffix(f".{mode}")
        cmd += [
            "valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
            "--toggle-collect=*prep_srv::serve", f"--callgrind-out-file={cg}",
        ]
        if mode == "profile":
            cmd += ["--compress-pos=no", "--compress-strings=no", "--separate-callers=32"]
    elif mode == "stack":
        ms = prefix.with_suffix(".massif")
        cmd += [
            "valgrind", "--tool=massif", "--quiet", "--stacks=yes", "--heap=no",
            "--max-snapshots=160", "--peak-inaccuracy=0.1", f"--massif-out-file={ms}",
        ]
    cmd += [str(binary), "serve", str(args.stack_size)]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stdin=subprocess.PIPE, text=True) as p:
        try:
            addr = p.stdout.readline().strip()
            assert addr.startswith("127.0.0.1:"), (cmd, addr)
            client = subprocess.check_output(
                ["taskset", "-c", args.client, str(ROOT / "base" / "time"),
                 "client", addr, op, str(n), str(width)],
                timeout=90, text=True,
            )
            server, _ = p.communicate(input="\n", timeout=20)
            assert p.returncode == 0, (cmd, p.returncode)
        finally:
            if p.poll() is None:
                p.kill()
    calls, size, alloc, requested, cpu = map(int, server.split())
    cn, p50, p99, total, ccpu = map(int, client.split())
    assert calls == n + 8 and cn == n, (calls, cn, n)
    row = dict(mode=mode, role=role, op=op, width=width, calls=calls,
               future=size, stack_size=args.stack_size, repetition=repeat)
    if mode == "count":
        row.update(alloc=alloc, alloc_bytes=requested)
    elif mode in ("cg", "profile"):
        ir = int(re.search(r"^summary: (\d+)", cg.read_text(), re.M)[1])
        assert ir > 0, "no prep_srv::serve samples"
        row.update(ir=ir)
    elif mode == "stack":
        sizes = re.findall(r"^mem_stacks_B=(\d+)", ms.read_text(), re.M)
        row.update(stack_bytes=max(map(int, sizes)))
    elif mode == "time":
        row.update(s_cpu=cpu / calls, c_cpu=ccpu / calls, p50=p50, p99=p99, rps=n * 1e9 / total)
    print(json.dumps(row), flush=True)


if __name__ == "__main__":
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["time", "count", "cg", "profile", "stack", "check"])
    parser.add_argument("role", nargs="+")
    parser.add_argument("--client", default="3")
    parser.add_argument("--server", default="3")
    parser.add_argument("--stack-size", type=int, default=131072)
    parser.add_argument("--rep", type=int, default=1)
    parser.add_argument("--n", type=int, nargs="+", default=[32, 128])
    parser.add_argument("--op", nargs="+", default=["bidi", "upload", "unary", "download"])
    parser.add_argument("--width", type=int, nargs="+", default=[54])
    args = parser.parse_args()
    for r in range(args.rep):
        for op in args.op:
            for n in args.n:
                for width in args.width:
                    for role in args.role if r % 2 == 0 else args.role[::-1]:
                        run(args, role, op, n, width, r)
