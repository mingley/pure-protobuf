"""Check fresh generated clones over multiple lengths and run distributions."""
from hashlib import shake_256, sha256
import json
from pathlib import Path
import re
import subprocess
import sys

sys.path.insert(0, 'docs/evidence/kernel-packed')
from cases import varint

WIDTHS = (1, 2, 4, 7, 8, 9, 12, 16, 31, 128)
COUNT = 1024


def cases():
    for w in WIDTHS:
        yield f"width{w}", [value(i, w) for i in range(COUNT)]
    for repeat in (2, 3, 5, 11):
        yield f"run{repeat}", [value(i//repeat, 8) for i in range(COUNT)]
    yield "prefix", [value(max(0, i-1), 8) for i in range(COUNT)]
    yield "suffix", [value(i if i<64 else i//2+64, 8) for i in range(COUNT)]
    yield "mixed", [value(i//2, WIDTHS[(i//2) % len(WIDTHS)]) for i in range(COUNT)]
    yield "mixed_empty", [b"" if i%5==2 else value(i//2, 8) for i in range(COUNT)]
    yield "large", [value(i//3, 512) for i in range(COUNT)]
    yield "unique_mixed", [value(i, WIDTHS[i%len(WIDTHS)]) for i in range(COUNT)]


def value(i, w):
    return shake_256(i.to_bytes(4, "little")).digest(w)


def capture(root):
    d = root/"extras"
    for case, items in cases():
        data = b"".join(b"\x0a" + varint(len(v)) + v for v in items)
        src = d/"data"/case
        src.write_bytes(data)
        subprocess.run([root/"wide", d/"desc", src], check=True, stdout=subprocess.DEVNULL)
        result = dict(case=case, wire=sha256(data).hexdigest())
        for arm in ("base", "fast"):
            p = d/arm
            subprocess.run([p/"time", src, "check"], check=True)
            heap = list(map(int, subprocess.check_output([p/"heap", src], text=True).split()))
            if len(heap)!=14:
                raise ValueError(case)
            profile = p/(case+".cg")
            subprocess.run(["valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
                            "--toggle-collect=*record_window*", "--compress-pos=no",
                            "--compress-strings=no", "--separate-callers=32",
                            f"--callgrind-out-file={profile}", p/"time", src, "read", "8", "profile"],
                           check=True, stdout=subprocess.DEVNULL)
            ir = int(re.search(r"^summary: (\d+)", profile.read_text(), re.M)[1])
            result[arm] = heap[7:] + [ir]
        print(json.dumps(result, separators=(",", ":")), flush=True)


def report(path):
    print("| Case | Requests | Requested bytes | Peak | Instructions | Change |")
    print("| --- | ---: | ---: | ---: | ---: | ---: |")
    for (name, items), row in zip(cases(), map(json.loads, path.read_text().splitlines()), strict=True):
        data = b"".join(b"\x0a" + varint(len(v)) + v for v in items)
        if row["case"] != name or row["wire"] != sha256(data).hexdigest():
            raise ValueError(name)
        a,b = row["base"], row["fast"]
        for stats in a,b:
            if len(stats)!=8 or not all(type(v) is int and v>0 for v in stats):
                raise ValueError(stats)
            n,total,live,usable,clear,left,peak,ir = stats
            if not (clear <= live <= peak <= total and live <= usable and clear <= left <= usable):
                raise ValueError(stats)
        costs=" | ".join(f"{a[i]:,} → {b[i]:,}" for i in (0,1,6))
        print(f"| {name} | {costs} | {a[-1]/8:,.0f} → {b[-1]/8:,.0f} | {b[-1]/a[-1]-1:+.2%} |")


if __name__ == "__main__":
    if len(sys.argv)==3 and sys.argv[1]=="capture":
        capture(Path(sys.argv[2]))
    else:
        report(Path(sys.argv[1]))
