"""Count repeated instructions in the two edited-Id consumers on Linux x86-64."""

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess

COUNT = 102400


def read_trace(path, binary):
    # The line following calls= is the inclusive callee cost. Count self rows once.
    counts = Counter()
    rows = iter(path.read_text().splitlines())
    for line in rows:
        if line.startswith("ob="):
            native = Path(line[3:]).resolve() == binary
        elif line.startswith("fn="):
            function = line[3:]
        elif line.startswith("calls="):
            if not next(rows).startswith("0x"):
                raise ValueError("unexpected edge record")
        elif line.startswith("0x"):
            address, _, ir = line.split()
            counts[native, function, int(address, 16)] += int(ir)
        elif line.startswith("totals: "):
            if sum(counts.values()) != int(line.split()[1]):
                raise ValueError("instruction totals do not balance")
            return counts
    raise ValueError("missing Callgrind totals")


def disassembly(binary):
    output = subprocess.check_output(
        ["objdump", "-dC", "--no-show-raw-insn", "-Mintel", binary], text=True
    )
    return {
        int(addr, 16): text.split(" <")[0].split("#")[0].strip()
        for addr, text in re.findall(r"^\s*([0-9a-f]+):\s+(.+)", output, re.MULTILINE)
    }


def profile(directory, binary, asm, peer, operation):
    label = peer + "-" + operation
    width = "3" if operation == "scalar" else "three"
    runs = []
    for count in (COUNT, COUNT * 2):
        path = directory / f"{label}-{count}.trace"
        subprocess.run([
            "valgrind", "--quiet", "--tool=callgrind", "--dump-instr=yes",
            "--compress-pos=no", "--compress-strings=no", f"--callgrind-out-file={path}",
            binary, peer, operation, width, str(count),
        ], check=True, stdout=subprocess.DEVNULL)
        runs.append(read_trace(path, binary))

    before, after = runs
    delta = after.copy()
    delta.subtract(before)
    groups = Counter()
    outside = {}
    noise = 0
    for (native, function, address), n in delta.items():
        if not n:
            continue
        if abs(n) < COUNT // 100:
            noise += abs(n)
        elif not native and function in ("malloc", "free"):
            groups[function] += n
        elif native and any(s in function for s in ("::write_to::", "::encode_raw::", "::encode_varint")):
            groups["writer"] += n
        elif native and n == COUNT:
            outside[address] = (function, asm[address])
            groups["outside"] += n
        else:
            raise ValueError((label, function, hex(address), n))
    if noise >= COUNT // 100 or len(outside) * COUNT != groups["outside"]:
        raise ValueError(f"{label} needs a new hot-path review")
    # Ignore absolute code locations when checking another link of the same build.
    signature = sha256()
    listing = directory / f"{label}.txt"
    with listing.open("x") as out:
        for i, (addr, (func, instruction)) in enumerate(sorted(outside.items()), 1):
            print(i, hex(addr), instruction, func, sep="\t", file=out)
            normalized = re.sub(r"^(call|j\w+)\s+[0-9a-f]+$", r"\1 target", instruction)
            normalized = re.sub(r"rip[+-]0x[0-9a-f]+", "rip", normalized)
            signature.update(f"{func} {normalized}\n".encode())
    return dict(totals=[sum(r.values()) for r in runs], counts=dict(groups),
                residual=sum(delta.values()) - sum(groups.values()),
                outside_sha256=signature.hexdigest())


def capture(choices, larger, directory):
    directory.mkdir()
    data = {"iterations": COUNT, "binaries": {}, "rows": {}}
    for binary, operations in ((choices, ("direct", "sized")), (larger, ("scalar",))):
        binary = binary.resolve(strict=True)
        digest = sha256(binary.read_bytes()).hexdigest()
        data["binaries"][binary.name] = digest
        asm = disassembly(binary)
        for op in operations:
            for peer in ("pbrs", "prost"):
                row = profile(directory, binary, asm, peer, op)
                data["rows"][peer + "-" + op] = row
        if sha256(binary.read_bytes()).hexdigest() != digest:
            raise ValueError("binary changed during profiling")
    (directory / "results.json").write_text(json.dumps(data, indent=2) + "\n")
    return data


COLUMNS = ("loop", "edit", "frame", "size", "setup", "check", "copy", "drop", "writer", "malloc", "free")


def reviewed_listings():
    # Each line starts with its first instruction number and a manually assigned role.
    listings = {}
    for section in Path(__file__).with_name("listings.txt").read_text().strip().split("\n\n"):
        header, *lines = section.splitlines()
        case = header.strip("[]")
        if case in listings:
            raise ValueError(f"duplicate listing for {case}")
        counts = Counter()
        signature = sha256()
        start = 1
        for line in lines:
            if line.startswith("@ "):
                function = line[2:]
                continue
            index, role, instructions = line.split(maxsplit=2)
            if int(index) != start or role not in COLUMNS:
                raise ValueError(f"invalid listing at {case} instruction {start}")
            for instruction in instructions.split(" | "):
                signature.update(f"{function} {instruction}\n".encode())
                counts[role] += 1
                start += 1
        listings[case] = signature.hexdigest(), counts
    return listings


def report(data):
    listings = reviewed_listings()
    if data["iterations"] != COUNT or data["rows"].keys() != listings.keys():
        raise ValueError("unexpected cases or iteration count")
    print("case", *COLUMNS, "total")
    for case, (digest, roles) in listings.items():
        row = data["rows"][case]
        if row["outside_sha256"] != digest:
            raise ValueError(f"{case} changed. Review its listing before assigning roles.")
        counts = Counter(row["counts"])
        if set(counts) != {"writer", "outside", "malloc", "free"} or min(counts.values()) <= 0:
            raise ValueError(f"{case} unexpected instruction groups")
        if counts.pop("outside") != sum(roles.values()) * COUNT:
            raise ValueError("listing length changed")
        for role, length in roles.items():
            counts[role] += length * COUNT
        lo, hi = row["totals"]
        if (not 0 < lo < hi or abs(row["residual"]) >= COUNT // 100
                or sum(counts[k] for k in COLUMNS) + row["residual"] != hi - lo):
            raise ValueError(f"{case} counts do not balance")
        print(case, *(f"{counts[k] / COUNT:g}" for k in COLUMNS), f"{(hi-lo)/COUNT:.6f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", nargs=3, type=Path, metavar=("CHOICES", "LARGER", "NEW_DIR"))
    args = parser.parse_args()
    if args.run:
        data = capture(*args.run)
        report(data)
    else:
        records = json.loads(Path(__file__).with_name("results.json").read_text())
        for key in ("original", "stock", "slot"):
            print(key)
            report(records[key])


if __name__ == "__main__":
    main()
