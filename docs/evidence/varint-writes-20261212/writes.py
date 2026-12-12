"""Measure or replay the PK-32h generated consumer. Run from a scratch directory."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
from statistics import median
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "scalar-encode-20261212"))


def costs(which, directory, fresh, *, targets=None):
    import stages as s

    if targets is None:
        targets = {(op, w) for op in ("setbuffer", "scalar", "batch") for w in (3, 4)}
    s.measure.TARGETS = targets
    peers = ("base",) if which == "before" else s.compare.PEERS
    data = s.read_or_capture(directory / (which + ".json"), fresh, s.compare.capture, peers)
    s.check_hashes(data, peers)
    s.check_ownership(data, peers)
    s.compare.report(data, peers)
    if which == "samples":
        before = json.loads((directory / "before.json").read_text())
        s.check_hashes(before, ("base",))
        s.check_ownership(before, ("base",))
        if not s.measure.compare_costs(data, before):
            raise SystemExit(1)


def timings(which, directory, fresh, *, extra_fixed=()):
    if which == "mixed":
        from mixed import peers

        binaries = ("base.mixed", "candidate.mixed")
    else:
        from orders import peers

        peers.CASES = [(op, w, count) for op, count in (
            ("setbuffer", 1_500_000), ("scalar", 800_000), ("batch", 12_000),
        ) for w in range(1, 11)]
        peers.CASES += [(op, w, count) for op, count in (
            ("buffer", 1_500_000), ("owned", 800_000),
        ) for w in (1, 2, 3, 4, 7, 8, 10)]
        peers.CASES += [
            ("name", 1, 500_000), ("name", 16384, 30_000), ("map", 16384, 30_000),
            ("widths", 256, 12_000), ("emit", 64, 60_000), ("negative", 256, 12_000),
            ("first", 64, 25_000), ("warm", 64, 350_000),
        ]
        peers.CASES.extend(extra_fixed)
        binaries = ("base.cpu", "candidate.cpu")

    path = directory / (which + ".json")
    if fresh:
        def hashes():
            return {p: sha256(Path(p).read_bytes()).hexdigest() for p in binaries}

        with path.open("x") as out:
            start = hashes()
            rows = list(peers.capture())
            if hashes() != start:
                raise ValueError("executable changed during the capture")
            json.dump(dict(binaries=start, rows=rows), out, separators=(",", ":"))
            out.write("\n")
    data = json.loads(path.read_text())
    if set(data["binaries"]) != set(binaries) or any(
            not re.fullmatch("[a-f0-9]{64}", h) for h in data["binaries"].values()):
        raise ValueError("unexpected executable names or fingerprints")
    if which == "orders":
        samples = json.loads((directory / "samples.json").read_text())
        if not data["binaries"].items() <= samples["binaries"].items():
            raise ValueError("executables changed after instruction capture")
    rows = data["rows"]
    peers.report(rows)  # Also validates all blocks and peer permutations.
    print("CPU and wall ns per operation, median paired speedup over base and CPU wins")
    for op, n, count in peers.CASES:
        values = [t for _, name, w, _, t in rows if (name, w) == (op, n)]
        ns = [median(t[p][i] / count for t in values)
              for i in (0, 1) for p in peers.compare.PEERS]
        ratios = [t["base"][0] / t["candidate"][0] for t in values]
        print(op, n, *(f"{v:.2f}" for v in ns), f"{median(ratios):.3f}",
              sum(r > 1 for r in ratios), "of", len(ratios))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("which", choices=("before", "samples", "orders", "mixed", "sweep"))
    parser.add_argument("--run", action="store_true")
    args = parser.parse_args()
    if args.which == "sweep":
        sys.path.insert(0, str(HERE.parent / "long-varint-20261212"))
        import measure_widths

        measure_widths.HERE = HERE
        measure_widths.run("sweep", args.run)
    else:
        report = costs if args.which in ("before", "samples") else timings
        report(args.which, Path.cwd() if args.run else HERE, args.run)
