"""Callgrind instructions and heap requests for generated SX clone controls."""
from pathlib import Path
import json, os, re, subprocess, sys

root = Path(sys.argv[1])
cases = [(f, f"{src}-{op}") for f in ("large",) for src in ("slice", "shared")
          for op in ("clone", "warm", "clone-read", "read", "drop", "edit", "forward")]
cases += [(f, "shared-clone-read") for f in ("large-bare", "large-none", "nested")]
cases += [("large", f"{src}-{op}") for src in ("slice", "shared")
          for op in ("warm-read", "warm-forward", "warm-edit", "cycle")]
cases += [(f"numbers-{n}", f"shared-{op}") for n in (1, 6, 7, 16)
          for op in ("clone", "warm", "warm-read", "warm-forward", "warm-edit", "read", "cycle")]
roles = ("base", "trial", "prost")


def profile(role):
    assert role in roles
    binary = root / ("base" if role == "prost" else role)
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    with (root / f"sx-{role}.jsonl").open("x") as dest:
        for case, mode in cases:
            peer = "prost" if role == "prost" else "pbrs"

            def run(exe, n, *prefix):
                cmd = [*prefix, binary / exe, data, case, mode, str(n), peer]
                return list(map(int, subprocess.check_output(cmd, text=True).split()))

            calls, size, count = run("count", 4)
            assert count == 4 and calls % count == size % count == 0
            path = root / f"{role}-{case}-{mode}.cg"
            run("time", 8, "valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                "--toggle-collect=*record_window", "--compress-pos=no", "--compress-strings=no",
                "--separate-callers=32", f"--callgrind-out-file={path}")
            src = path.read_text()
            ir = int(re.search(r"^summary: (\d+)$", src, re.M)[1])
            assert ir and "events: Ir" in src and f"totals: {ir}\n" in src
            sys.path.insert(0, str(root / "sxtools"))
            from flame import frames_for
            frames = frames_for(path)
            assert frames[("sx_large_decode::record_window",)] == ir, path
            clone = sum(cost for stack,cost in frames.items()
                        if "PackedInner" in stack[-1] and stack[-1].endswith("::clone_boxed"))
            alloc = sum(cost for stack,cost in frames.items()
                        if len(stack) > 1 and "PackedInner" in stack[-2] and
                        stack[-2].endswith("::clone_boxed") and stack[-1] == "malloc")
            print(json.dumps([case, mode, calls, size, ir, clone, alloc]), file=dest, flush=True)


def inspect():
    results = {}
    for role in roles:
        lines = (root / f"sx-{role}.jsonl").read_text().splitlines()
        for key, row in zip(cases, map(json.loads, lines), strict=True):
            case, mode, calls, size, ir, clone, alloc = row
            assert key == (case, mode)
            assert all(type(number) is int and number >= 0 for number in row[2:])
            assert ir > 0 and alloc <= clone <= ir and calls % 4 == size % 4 == 0
            results[role, key] = calls//4, size//4, ir/8, clone/8, alloc/8
    print("input operation base.calls base.bytes trial.calls trial.bytes prost.calls prost.bytes base.Ir trial.Ir prost.Ir change base.clone trial.clone base.malloc trial.malloc")
    for key in cases:
        a,b,p = [results[role, key] for role in roles]
        print(*key, *a[:2], *b[:2], *p[:2], f"{a[2]:.2f} {b[2]:.2f} {p[2]:.2f}",
              f"{(b[2]/a[2]-1)*100:+.3f}%", f"{a[3]:.2f} {b[3]:.2f} {a[4]:.2f} {b[4]:.2f}")


if __name__ == "__main__":
    if len(sys.argv) > 2:
        profile(sys.argv[2])
    else:
        inspect()
