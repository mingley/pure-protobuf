"""Attribute packed and output allocation calls on the uninstrumented Linux binary."""
from collections import Counter
from pathlib import Path
from subprocess import check_call, DEVNULL
from tempfile import TemporaryDirectory

from check import compare


def profile(path, op, length, count):
    check_call([
        "valgrind", "--quiet", "--tool=callgrind", "--compress-strings=no",
        "--compress-pos=no", "--separate-callers=12", f"--callgrind-out-file={path}",
        "./candidate.cpu", "pbrs", op, str(length), f"{count:06}",
    ], stdout=DEVNULL)
    calls = Counter()
    callee = ""
    for line in path.read_text().splitlines():
        if line.startswith("cfn="):
            callee = line[4:]
        elif line.startswith("calls="):
            name = callee.split("'", 1)[0]
            if name not in {"malloc", "calloc", "realloc"}:
                continue
            if "pbrs::packed::PackedCodec>::encode" in callee:
                site = "packed"
            elif "pbrs::message::Serialize>::serialize" in callee:
                site = "output"
            else:
                site = "other"
            calls[site, name] += int(line.split()[0][6:])
    return calls


if __name__ == "__main__":
    with TemporaryDirectory() as scratch:
        for op in ("emit", "cached"):
            for length in (1, 64, 256):
                # Subtract process setup, validation and identical warmups.
                trace = Path(scratch) / "calls"
                delta = profile(trace, op, length, 2048)
                delta.subtract(profile(trace, op, length, 1024))
                measured, _ = compare.run("candidate", op, length, "alloc", 1024)
                if sum(delta.values()) != measured or any(
                    n < 0 or n % 1024 or (site == "other" and n)
                    for (site, _), n in delta.items()
                ):
                    raise ValueError(f"unreconciled allocator calls for {op} {length}: {delta}")
                print(op, length, *(f"{s}.{f}={n//1024}" for (s, f), n in sorted(delta.items()) if n))
