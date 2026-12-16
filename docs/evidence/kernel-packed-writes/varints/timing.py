"""Repeat the sparse A/A/B suite and include the packed integer inputs."""
from pathlib import Path
from runpy import run_path
import sys

suite = run_path(str(Path(__file__).resolve().parent.parent / "sparse/timing.py"))
PEERS = suite["PEERS"]
PEERS.update({"varint": 65536, "negative-first": 131072, "long-pair": 131072,
              "small-long-pair": 131072, "mixed-1": 65536})
read = suite["read"]

if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] in ("--peers", "--controls"):
        suite["measure"](Path(sys.argv[2]), sys.argv[1] == "--peers")
    else:
        root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
        suite["report"](root)
        for (name, _), rows in read(root / "peers.jsonl", True).items():
            met = sum(2 * r["upb"] >= 3 * r["final"] for r in rows)
            print(name, "at least 1.5x vs C upb", met, "/", len(rows))
