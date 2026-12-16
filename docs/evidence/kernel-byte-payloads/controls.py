"""UK-07x. Extra byte distributions for generated Rust and C upb."""
import argparse
from hashlib import shake_256
from pathlib import Path
from statistics import median
import subprocess
import sys

sys.path[:0] = ["docs/evidence/kernel-packed-decode", "docs/evidence/kernel-packed"]
from cases import varint
import timing


def messages():
    # Same wire lengths as b256-8, b1024-8 and b1024-0, without relying
    # on the canonical generator's 26-value cycle. Match its batch sizes.
    values = [shake_256(i.to_bytes(4, "little")).digest(8) for i in range(1024)]
    yield "unique8", 48, 1, values[:8]
    yield "unique256", 2, 1, values[:256]
    yield "unique1024", 1, 1, values
    yield "empty1024", 1, 1, [b""] * 1024
    yield "pairs1024", 1, 1, [v for v in values[:512] for _ in range(2)]
    yield "same1024", 1, 1, [values[0]] * 1024
    # Same first and last bytes, all distinct. The split case breaks up
    # nonempty runs before every eighth value with a complete empty field.
    yield "sentinel1024", 1, 1, [b"<" + v[1:-1] + b">" for v in values]
    yield "split1024", 1, 1, [v if i % 8 != 7 else b"" for i, v in enumerate(values)]
    yield "long32", 12, 1, [shake_256(v).digest(512) for v in values[:32]]
    # With replacement, each alphabet a power of two. Reuse the same draws
    # across alphabets and compare string validation on 8-byte UTF-8 labels.
    draws = shake_256(b"UK-07x draws").digest(1024)
    for n in (4, 16, 32):
        yield f"draw{n}", 1, 1, [values[i % n] for i in draws]
    yield "labels16", 1, 2, [f"λ{i % 16:06d}".encode() for i in draws]


def wire(field, values):
    # Repeated empty values must be emitted, unlike a singular default.
    return b"".join(varint(8 * field + 2) + varint(len(v)) + v for v in values)


SIZES = {name: n for name, n, _, _ in messages()}


def heap_rows(text, fields):
    rows = [list(map(int, line.split())) for line in text.splitlines()]
    if fields not in (12, 14) or len(rows) != 2 or any(2 * len(row) != fields for row in rows):
        raise ValueError("expected equal-width parse and clone measurements")
    for row in rows:
        requests, total, live, usable, cleared, after, *peak = row
        if not (requests > 0 and 0 < cleared <= live <= total and live <= usable
                and cleared <= after <= usable and (not peak or live <= peak[0] <= total)):
            raise ValueError(f"inconsistent heap measurement: {row}")
    return rows


def prepare(source, dest, fields=None):
    dest.mkdir()
    data = dest / "data"
    data.mkdir()
    binaries = [f"{role}/{tool}" for role in ("base", "fast") for tool in ("time", "count", "heap")]
    for f in ("desc", "peer", *binaries):
        path = dest / f
        path.parent.mkdir(exist_ok=True)
        path.symlink_to((source / f).resolve(strict=True))
    for name, _, field, values in messages():
        path = data / name
        path.write_bytes(wire(field, values))
        # These paths decode and verify byte-for-byte reserialization before timing.
        subprocess.run([dest / "peer", dest / "desc", path], check=True)
        for arm in ("base", "fast"):
            subprocess.run([dest / arm / "time", path, "check"], check=True)
    if fields:
        for arm in ("base", "fast"):
            with (dest / f"{arm}.heap").open("x") as output:
                for path in sorted(data.iterdir()):
                    text = subprocess.check_output([dest / arm / "heap", path], text=True)
                    parse, clone = heap_rows(text, fields)
                    print(path.name, *parse, *clone, file=output)

    # Keep malformed tails out of data/ and the valid timing schedule.
    # C returns 1 when verify_write rejects. Rust's positive-only reader
    # unwraps parse(), so check for ParseError in the diagnostic.
    bad = dest / "invalid"
    bad.mkdir()
    (bad / "short-ninth").write_bytes(wire(1, [b"a" * 8] * 8) + b"\x0a\x08short")
    (bad / "utf8-ninth").write_bytes(wire(2, [b"x" * 8] * 8 + [b"\xff"]))

    for path in bad.iterdir():
        if subprocess.run([dest / "peer", dest / "desc", path]).returncode != 1:
            raise ValueError(f"unexpected C result for {path}")
        for arm in ("base", "fast"):
            proc = subprocess.run([dest / arm / "time", path, "check"], capture_output=True)
            if proc.returncode <= 0 or b"ParseError" not in proc.stderr:
                raise ValueError(f"unexpected {arm} result for {path}")


def measure(dest):
    for name, _, field, values in messages():
        if (dest / "data" / name).read_bytes() != wire(field, values):
            raise ValueError(f"changed input: {name}")
    timing.SIZES = SIZES
    timing.measure(dest)


def report(dest):
    rows = timing.read(dest, SIZES)
    for row in rows:
        if type(row["n"]) is not int or any(type(x) is not int for k in timing.ARMS for x in row[k]):
            raise ValueError("expected integer counts and timestamps")
    print("case, distinct values, CPU ns (old / repeat / new / C), "
          "paired old/new, repeat/new, C/new, ≥1.5× C pairs")
    for name, n, _, values in messages():
        group = [r for r in rows if r["case"] == name]
        ns = [round(median(r[k][0] for r in group) / (n * 256), 2) for k in timing.ARMS]
        ratios = [round(median(r[k][0] / r["fast"][0] for r in group), 4)
                  for k in ("base", "again", "upb")]
        hits = sum(2 * r["upb"][0] >= 3 * r["fast"][0] for r in group)
        print(name, len(set(values)), ns, *ratios, hits)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="command", required=True)
    for cmd in ("prepare", "measure", "report"):
        sub = actions.add_parser(cmd)
        if cmd == "prepare":
            sub.add_argument("source", type=Path, help="generated bytes directory")
            sub.add_argument("--fields", type=int, choices=(12, 14),
                             help="also record parse and clone heaps (14 includes peak requested bytes)")
        sub.add_argument("dest", type=Path)
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args.source, args.dest, args.fields)
    elif args.command == "measure":
        measure(args.dest)
    else:
        report(args.dest)
