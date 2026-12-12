"""Repeat generated widths and signed-ID controls in six orders on three CPUs."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-output-20261212"))
import peers

peers.CASES = [("scalar", w, 1_000_000) for w in range(1, 11)]
peers.CASES.extend(("batch", w, 20_000) for w in range(1, 11))
peers.CASES.extend([
    ("negative", 64, 60_000), ("negative", 256, 16_000), ("widths", 256, 20_000),
    ("emit", 64, 100_000), ("emit", 256, 35_000), ("cached", 64, 100_000),
    ("first", 64, 45_000), ("roundtrip", 64, 80_000), ("warm", 64, 250_000),
])

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        for binary, digest in json.loads(Path("samples.json").read_text())["binaries"].items():
            if sha256(Path(binary).read_bytes()).hexdigest() != digest:
                raise ValueError(f"{binary} changed")
        with Path("orders.json").open("x") as out:
            data = list(peers.capture())
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads((HERE / "orders.json").read_text())
    peers.report(data)
    print("CPU wins over baseline in paired blocks")
    for op, n, _ in peers.CASES:
        pairs = [t for _, name, size, _, t in data if (name, size) == (op, n)]
        print(op, n, sum(t["candidate"][0] < t["base"][0] for t in pairs), "of", len(pairs))
