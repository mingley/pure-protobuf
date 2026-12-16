"""Check generated parse and clone on varied dictionaries and changes after the sample."""
import argparse
from collections import defaultdict
from hashlib import sha256, shake_256
import json
from pathlib import Path
from statistics import median
import subprocess
import sys
import tempfile

sys.path.insert(0, "docs/evidence/kernel-byte-payloads")
from controls import heap_rows, wire


def fixtures():
    values = [shake_256(i.to_bytes(4, "little")).digest(8) for i in range(1024)]
    for n in (8, 16, 32, 64, 128):
        for seed in range(64):
            ids = shake_256(b"UK-07ad" + bytes([seed])).digest(1024)
            draws = [values[i % n] for i in ids]
            yield f"draw{n}/{seed}", 1, draws
            if n <= 64:
                yield f"covered{n}/{seed}", 1, [values[i % n] for i in range(64)] + draws[64:]
    ids = shake_256(b"UK-07x draws").digest(1024)
    for pos in range(64, 80):
        draws = [values[i % 16] for i in ids]
        draws[pos] = values[16]
        yield f"one/{pos}", 1, draws
        yield f"switch/{pos}", 1, draws[:pos] + values[pos:]
    for width in (1, 2, 3, 5, 6, 7, 8, 9, 13, 14, 15, 16, 17, 31, 63, 127):
        labels = [(bytes([65+i]) * width) for i in range(32)]
        yield f"strings/{width}", 2, [labels[i % 32] for i in ids[:224]]
    for count in (1, 2, 4, 7, 8, 9, 10, 24):
        labels = [b"<"+bytes([65+i])+b"..>" for i in range(count+1)]
        yield f"collision/{count}", 2, [labels[0]] * 72 + [labels[i % len(labels)] for i in ids[72:]]

    bank = [i.to_bytes(8, "little") for i in range(2048)]
    cycle = bank[:8] * 256

    # The 128-slot check starts at a block boundary, not at the missing value.
    for start in (64, 72):
        for remaining in (127, 128, 129):
            values = cycle[:start + remaining]
            values[start + 1] = bank[8]
            yield f"window/{start}-{remaining}", 1, values

    # Eight additional labels fit. Change where the ninth arrives.
    for pos in (191, 192, 193):
        values = cycle[:1024]
        values[65:73] = bank[8:16]
        values[pos] = bank[16]
        yield f"ninth/{pos}", 1, values

    # All tail labels recur, but only some of the first 32 are in the sample.
    # Vary how many of the next 32 point into the initial sample.
    for hits in (8, 9):
        values = cycle[:64] + bank[8:16] * 120
        values[64] = bank[0]
        values[97-hits:96] = cycle[:hits-1]
        yield f"hits/{hits}", 1, values

    # One unseen ID at 65, then an abrupt transition just past lookahead.
    # Before recovery, a failed first block can select the long run path.
    for n in (256, 512, 1024, 2048):
        for group, name in ((1, "distinct-tail"), (2, "paired-tail")):
            values = [bank[(i // group) % 8] for i in range(192)]
            values[65] = bank[8]
            values.extend(bank[i // group] for i in range(192, n))
            yield f"{name}/{n}", 1, values

    # Distinct first bytes and a fixed suffix give 64 independent wire keys.
    # Vary allocation size across glibc bins. Header addresses are unobserved.
    for width in (8, 24, 25, 40, 41, 57, 73, 89, 105):
        labels = [bytes([33 + i]) + b"x" * (width - 1) for i in range(64)]
        yield f"pointer-cycle/{width}", 2, labels * 4
        yield f"pointer-first/{width}", 2, labels + [labels[0]] * 192


def capture(root):
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp)/"data"
        for name, tag, values in fixtures():
            data = wire(tag, values)
            src.write_bytes(data)
            subprocess.run([root/"peer", root/"desc", src], check=True, stdout=subprocess.DEVNULL)
            row = dict(name=name, wire=sha256(data).hexdigest())
            for role in ("base", "fast"):
                stats = subprocess.check_output([root/role/"heap", src], text=True)
                row[role] = heap_rows(stats, 14)
            print(json.dumps(row, separators=(",", ":")))


def report(path):
    rows = defaultdict(list)
    for (name, tag, values), row in zip(fixtures(), map(json.loads, path.read_text().splitlines()), strict=True):
        if row["name"] != name or row["wire"] != sha256(wire(tag, values)).hexdigest():
            raise ValueError(name)
        for arm in ("base", "fast"):
            if not all(type(v) is int for stats in row[arm] for v in stats):
                raise ValueError(name)
            heap_rows("\n".join(" ".join(map(str, stats)) for stats in row[arm]), 14)
        rows[name.split("/")[0]].append(row)
    for i, op in enumerate(("Parse", "Clone")):
        print(f"## {op} requests\n")
        print("| Input | Cases | Prior median | New median | Fewer | Equal | More | Largest increase |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for key, group in rows.items():
            a, b = ([r[arm][i][0] for r in group] for arm in ("base", "fast"))
            delta = [y-x for x, y in zip(a, b, strict=True)]
            print(f"| {key} | {len(a)} | {median(a):g} | {median(b):g} | "
                  f"{sum(d<0 for d in delta)} | {sum(d==0 for d in delta)} | "
                  f"{sum(d>0 for d in delta)} | {max(0, max(delta))} |")
        if not i:
            print()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("path", type=Path)
    p.add_argument("--capture", action="store_true")
    args = p.parse_args()
    (capture if args.capture else report)(args.path)
