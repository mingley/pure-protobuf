"""Compare allocator requests for repeated messages in generated pbrs and Prost."""
import argparse
import gzip
import json
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
CASES = [
    ("Payload first, then 5", "sharehighbefore", 5, "parse"),
    ("4 then payload", "sharehighafter", 4, "parse"),
    ("5 then payload", "sharehighafter", 5, "parse"),
    ("6 then payload", "sharehighafter", 6, "parse"),
    ("5 then 64 KiB", "sharehighlargeafter", 5, "parse"),
    ("5 then payload, borrowed", "slicehighafter", 5, "parse"),
    ("5 + 10", "sharehighdouble", 5, "parse"),
    ("5 + 16", "sharehighsixteen", 5, "parse"),
    ("5 + 16, append and merge", "sharehighsixteen", 5, "both"),
    ("256 without payload", "sharehighonly", 256, "parse"),
]


def compare(source, lookup):
    print(source)
    print(f"{'Child messages':32} {'pbrs':>15} {'Prost':>15}")
    for title, mode, n, op in CASES:
        cells = []
        for peer in ("pbrs", "prost"):
            calls, size = lookup(peer, mode, n, op)
            cells.append(f"{calls} / {size:,}")
        print(f"{title:32} {cells[0]:>15} {cells[1]:>15}")
    print("Calls / requested bytes per operation, including growth.")
    print("Shared input and a 4 KiB payload unless marked. A + B counts children before and after it.")


def saved():
    data = json.loads(gzip.decompress((HERE / "samples.json.gz").read_bytes()))

    def lookup(peer, mode, n, op):
        key = "current" if peer == "pbrs" else peer
        row = data["allocations"][key]["rows"][f"{mode}{n} {op}"]
        return row["calls"], row["bytes"]

    compare("Saved at 8a7e12c", lookup)


def live():
    with tempfile.TemporaryDirectory() as work:
        subprocess.run(["bash", HERE / "build.sh", "--pair"], cwd=work, check=True)
        binary = Path(work) / "field.alloc"
        revision = (Path(work) / "revision").read_text().strip()

        def lookup(peer, mode, n, op):
            iterations = 1000
            args = [binary, peer, op, mode, str(n), str(iterations)]
            raw = subprocess.check_output(args, text=True)
            _, _, calls, size = map(int, raw.split(","))
            if min(calls, size) < 0 or calls % iterations or size % iterations:
                raise ValueError(f"unexpected allocation totals for {peer} {mode} {n} {op}")
            return calls // iterations, size // iterations

        compare(f"Measured at {revision}", lookup)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true", help="build committed HEAD and measure locally")
    if parser.parse_args().live:
        live()
    else:
        saved()
