"""Exercise complete and partial string runs against both Rust builds and C upb."""
from hashlib import shake_256
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, "docs/evidence/kernel-byte-payloads")
from controls import heap_rows, wire


def cases():
    pool = [shake_256(i.to_bytes(4, "little")).digest(8) for i in range(1024)]
    for width in (2, 3, 4, 5, 7, 8, 9, 15, 16, 17):
        for n in (7, 8, 9, 16, 31, 32, 64, 65, 72, 127, 128, 129, 256, 1024):
            yield f"gap{width}-{n}", 1, [v if (i + 1) % width else b"" for i, v in enumerate(pool[:n])]
    for sparse in (1, 2, 3, 4, 7, 8, 9, 13, 16, 63, 64):
        for n in (1, 4, 8, 16, 32):
            yield f"single{sparse}-{n}", 1, sum(([v] + [b""] * sparse for v in pool[:n]), [])
    for before in range(1, 9):
        for gap in (1, 2, 4, 7, 8, 9, 63, 64):
            for after in (0, 1, 6, 7, 8, 9, 63, 64, 65):
                yield f"bridge{before}-{gap}-{after}", 1, pool[:before] + [b""] * gap + pool[8:8+after]
    for prior in (0, 1, 3, 5, 7, 9, 17):
        for n in (7, 8, 9, 15, 16, 17, 32, 64):
            yield f"prefix{prior}-{n}", 1, sum(([v, b""] for v in pool[:prior]), []) + pool[prior:prior+n] + [b""]
    for split in range(1, 9):
        labels = [f"λ{i:06d}".encode() for i in range(128)]
        yield f"utf8-{split}", 2, [v if (i + split) % 8 else b"" for i, v in enumerate(labels)]


def donors():
    keys = {"gap2-32", "gap8-1024", "single16-32", "prefix7-64",
            "bridge7-1-65", "bridge7-2-65", "utf8-3"}
    for name, field, values in cases():
        if name in keys:
            for n in (1, 2, 4, 8, 64):
                yield f"{name}/{n}", field, values, n


def capture(out, root, fused=None):
    out.mkdir()
    path = out / "wire"
    for role in ("base", "fast"):
        with (out / (role + ".heap")).open("x") as stream:
            for name, field, values in cases():
                path.write_bytes(wire(field, values))
                if role == "base":
                    subprocess.run([root / "peer", root / "desc", path], check=True)
                subprocess.run([root / role / "time", path, "check"], check=True)
                raw = subprocess.check_output([root / role / "heap", path], text=True)
                parse, clone = heap_rows(raw, 14)
                print(name, *parse, *clone, file=stream)
        if fused is not None:
            with (out / (role + ".fused")).open("x") as stream:
                for key, field, values, n in donors():
                    path.write_bytes(wire(field, values))
                    row = subprocess.check_output([fused / role / "donor", path, str(n)], text=True)
                    print(key, row.strip(), file=stream)
    path.unlink()


def differences(root, fused=False):
    suffix = ".fused" if fused else ".heap"
    arms = [(root / (role + suffix)).read_text().splitlines() for role in ("base", "fast")]
    expected = donors() if fused else cases()
    operations = ("fused",) if fused else ("parse", "clone")
    for (name, *_), base, fast in zip(expected, *arms, strict=True):
        data = []
        for row in (base, fast):
            tag, *numbers = row.split()
            if tag != name or len(numbers) != (7 if fused else 14):
                raise ValueError(row)
            # Use the same consistency checks on each seven-counter record.
            second = numbers if fused else numbers[7:]
            rows = heap_rows(" ".join(numbers[:7]) + "\n" + " ".join(second), 14)
            data.append(rows[:len(operations)])
        for operation, a, b in zip(operations, *data, strict=True):
            yield operation, name, [y - x for x, y in zip(a, b, strict=True)]


def replay(root, fused=False):
    groups = {}
    for op, key, delta in differences(root, fused):
        groups.setdefault(op, []).append((key, delta))
    for op, changes in groups.items():
        print(op, len(changes), "cases")
        for k, label in enumerate(("requests", "total", "live", "usable", "cleared", "held", "peak")):
            diff = [row[k] for _, row in changes]
            print(label, sum(x < 0 for x in diff), "lower,", sum(x > 0 for x in diff),
                  "higher, delta range", min(diff), max(diff))
            if k not in (3, 5) and (max(diff) > 0 or (op == "clone" and min(diff) < 0)):
                raise ValueError(f"{op} {label} changed outside the expected range")


def check(study):
    first, repeat = (study / phase / "sparse" for phase in ("first", "repeat"))
    for role in ("base", "fast"):
        name = role + ".heap"
        if (first / name).read_bytes() != (repeat / name).read_bytes():
            raise ValueError(f"{name} differs between builds")
    replay(first)
    replay(repeat)
    replay(repeat, True)


if __name__ == "__main__":
    if len(sys.argv) == 2:
        check(Path(sys.argv[1]))
    elif len(sys.argv) in (3, 4):
        dest = Path(sys.argv[1])
        capture(dest, *map(Path, sys.argv[2:]))
        replay(dest)
        if len(sys.argv) == 4:
            replay(dest, True)
    else:
        sys.exit("usage: shapes.py STUDY | OUTPUT PARSE_BYTES_BINARIES [FUSION_BINARIES]")
