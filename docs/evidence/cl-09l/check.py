"""Compare generated unary storage or the complete RPC allocation samples."""
from pathlib import Path
from hashlib import sha256
from itertools import product
import json
import subprocess
import re
import sys


ARMS = ("base", "candidate")


def require(ok, failure):
    if not ok:
        raise ValueError(failure)


def table(arm):
    rows = {}
    for line in (Path(arm) / "inspect.txt").read_text().splitlines():
        width, timeout, handle, allocs, n = map(int, line.split())
        key = width, timeout
        require(key not in rows and handle > 0 and allocs == 1 and n > 0, (arm, line))
        rows[key] = handle, allocs, n
    require(set(rows) == set(product((0, 54), (0, 5))), "missing inspect row")
    return rows


def stack(arm):
    # The probe and the library may each instantiate the same unary future.
    # Pair by raw symbol, never by the order of equal demangled names.
    binary = Path(arm) / "count"
    with binary.open("rb") as f:
        header = f.read(20)
    require(header[:6] == b"\x7fELF\x02\x01" and header[18:] == b"\x3e\x00", "expected ELF x86-64")
    raw = {}
    for line in subprocess.check_output(["nm", "-n", binary], text=True).splitlines():
        if m := re.fullmatch(r"([\da-f]+) [tT] (\S+)", line):
            raw.setdefault(m[1], []).append(m[2])
    symbols = {}
    for line in subprocess.check_output(["nm", "-nC", binary], text=True).splitlines():
        m = re.fullmatch(r"([\da-f]+) [tT] (<pbrs_grpc::client::channel::Channel>::unary::<.*Hello.*>::\{closure#0\})", line)
        if not m:
            continue
        symbol, = raw[m[1]]
        require(symbol not in symbols, symbol)
        addr = int(m[1], 16)
        code = subprocess.check_output([
            "objdump", "-d", "--no-show-raw-insn", f"--start-address={addr}",
            f"--stop-address={addr+64}", binary
        ], text=True)
        ops = re.findall(r"^\s*[0-9a-f]+:\s+(.+)", code, re.M)
        symbols[symbol] = dict(name=m[2], address=m[1], ops=ops)
    return dict(sha256=sha256(binary.read_bytes()).hexdigest(), symbols=symbols)


def reservation(ops):
    size = 0
    reserved = False
    for op in ops:
        if op.startswith("push "):
            size += 8
        elif match := re.fullmatch(r"sub\s+\$0x([0-9a-f]+),%rsp", op):
            size += int(match[1], 16)
            reserved = True
        elif not re.fullmatch(r"movq\s+\$0x0,\(%rsp\)", op):
            require(reserved, ops)
            return size
    raise ValueError("incomplete prologue")


def compare_stack(saved=False):
    if saved:
        data = json.loads(Path("stack.json").read_text())
    else:
        data = {arm: stack(arm) for arm in ARMS}
    for arm in ARMS:
        pin = (Path(arm) / "count.sha256").read_text().splitlines()[0]
        require(pin == data[arm]["sha256"] + "  " + arm + "/count", pin)
    base, candidate = (data[arm]["symbols"] for arm in ARMS)
    require(base.keys() == candidate.keys() and any("HelloReply" in k for k in base), "poll symbols differ")
    for key, row in base.items():
        require(row["name"] == candidate[key]["name"], key)
        before, after = reservation(row["ops"]), reservation(candidate[key]["ops"])
        print("Unary poll entry", row["address"], candidate[key]["address"], before, after)
        require(after <= before, (key, before, after))
    if not saved:
        Path("stack.json").write_text(json.dumps(data, indent=2) + "\n")


def layout(saved=False):
    base, candidate = map(table, ARMS)
    for key, before in base.items():
        after = candidate[key]
        print("wire / timeout, handle / allocations / requested bytes", key, before, after)
        require(before[:2] == after[:2] and after[2] <= before[2], (key, before, after))
        if saved:
            require(before == after == (32, 1, 5680), key)


def schedule():
    for us, repeat, op, calls, width in product(
        (0, 5000000), range(3), ("bidi", "upload", "unary", "download"), (32, 128), (54, 1024)
    ):
        for role in ARMS if repeat != 1 else reversed(ARMS):
            yield op, width, us, calls, repeat, role


def counts(saved=False):
    data = {}
    lines = Path("count.jsonl").read_text().splitlines()
    fields = ("op", "width", "timeout_us", "measured_rpc", "repetition", "role")
    for line, expected in zip(lines, schedule(), strict=True):
        row = json.loads(line)
        key = tuple(row[k] for k in fields)
        require(key == expected and row["mode"] == "count", row)
        for k in (*fields[1:5], "calls", "alloc", "alloc_bytes"):
            require(type(row[k]) is int and row[k] >= 0, row)
        require(row["calls"] == key[3] + 8 and row["alloc_bytes"] >= row["alloc"] > 0, row)
        data[key] = row["alloc"], row["alloc_bytes"]
    print(len(data), "rows,", sum(k[3] for k in data), "measured RPCs")
    for group in sorted(set(k[:3] for k in data)):
        op, width, us = group
        savings = []
        for n, i in product((32, 128), range(3)):
            a, b = (data[group + (n, i, arm)] for arm in ARMS)
            require(b[0] <= a[0] and b[1] <= a[1], (group, a, b))
            if op == "unary" and us:
                require(100 * b[1] <= 98 * a[1], (group, a, b))
            savings.append((a[1] - b[1]) / n)
            if saved:
                delta = {"unary": 2400, "download": 208}.get(op, 0) if us else 0
                require(a[0] == b[0] and a[1] - b[1] == delta * n, (group, a, b))
        print(group, "requested bytes saved per RPC", savings)
        if saved and us:
            slopes = set()
            for i in range(3):
                def pair(arm):
                    lo, hi = (data[group + (n, i, arm)] for n in (32, 128))
                    require(all(y >= x and (y-x) % 96 == 0 for x, y in zip(lo, hi)), (lo, hi))
                    return tuple((y-x) // 96 for x, y in zip(lo, hi))
                slopes.add((*pair("base"), pair("candidate")[1]))
            (requests, before, after), = slopes
            name = {"bidi": "Bidirectional", "download": "Server stream",
                    "upload": "Client stream", "unary": "Unary"}[op]
            line = f"| {name} | {width:,} | {requests} | {before:,} | {after:,} | {before - after:,} |"
            require(line in Path("README.md").read_text().splitlines(), line)


def replay():
    import os
    os.chdir(Path(__file__).resolve().parent)
    for line in Path("SHA256SUMS").read_text().splitlines():
        digest, name = line.split("  ")
        require(sha256(Path(name).read_bytes()).hexdigest() == digest, name)
    layout(saved=True)
    compare_stack(saved=True)
    counts(saved=True)


if __name__ == "__main__":
    {"layout": layout, "stack": compare_stack, "count": counts, "saved": replay}[sys.argv[1]]()
