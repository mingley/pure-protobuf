"""Repeat each generated scalar operation with varying input widths."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
from subprocess import check_output

HERE = Path(__file__).resolve().parent
from orders import paired_report, peers


def sample(peer, op, shape, mode, count):
    assert mode == "cpu"
    binary, backend = ("base", "prost") if peer == "prost" else (peer, "pbrs")
    result = check_output([f"./{binary}.mixed", backend, op, shape, str(count)], text=True)
    cpu, wall, _, _ = result.strip().split(",")
    return [int(cpu), int(wall)]


peers.compare.run = sample
peers.CASES = [(op, shape, 800_000) for op in ("setsize", "setbuffer", "scalar")
               for shape in ("short", "wide", "all")]

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        with Path("mixed.json").open("x") as out:
            hashes = {p: sha256(Path(p).read_bytes()).hexdigest()
                      for p in ("base.mixed", "candidate.mixed")}
            data = dict(binaries=hashes, rows=list(peers.capture()))
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads((HERE / "mixed.json").read_text())
    paired_report(data["rows"])
