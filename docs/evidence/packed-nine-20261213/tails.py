"""Record individual warm reads in a separate executable, including timer overhead."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
import subprocess

BLOCKS, N = 16, 1024
CASES = ("readnine", "readrange", "readlarge")
PEERS = ("pbrs", "prost")
BUILDS = ("base", "trial")


def capture(inputs, suffix):
    cpu = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
    hashes = {b: hashlib.sha256(Path(b + suffix).read_bytes()).hexdigest() for b in BUILDS}
    rows = []
    for block in range(BLOCKS):
        cases = list(inputs)
        random.Random(972 + block // 2).shuffle(cases)
        for i, case in enumerate(cases):
            peers = PEERS if i else PEERS + ("clock",)
            for peer in peers[::1 if (block + i) % 2 else -1]:
                for rev in BUILDS[::1 if (block + i + peers.index(peer)) % 2 else -1]:
                    output = subprocess.check_output(
                        ["./" + rev + suffix, peer, case, "256", str(N), "tails"])
                    rows.append([block, "clock" if peer == "clock" else case, peer, rev,
                                 list(map(int, output.splitlines()))])
    return dict(cpu=cpu, sha256=hashes, rows=rows)


def report(result, inputs):
    expected = {(case, peer) for case in inputs for peer in PEERS} | {("clock", "clock")}
    missing = {(block, c, p, b) for block in range(BLOCKS) for c, p in expected for b in BUILDS}
    samples = {(c, p, b): [] for c, p in expected for b in BUILDS}
    for block, case, peer, rev, ns in result["rows"]:
        missing.remove((block, case, peer, rev))
        if len(ns) != N or not all(type(x) is int and x >= 0 for x in ns):
            raise ValueError("invalid sample")
        samples[case, peer, rev].extend(ns)
    if missing or result["sha256"].keys() != set(BUILDS):
        raise ValueError("incomplete latency capture")
    print("CPU", result["cpu"], "nearest rank in ns, including clock overhead")
    print("case       peer   build       p50     p99")
    for (case, peer, rev), ns in sorted(samples.items()):
        ns.sort()
        p50, p99 = (ns[(len(ns) * p + 99) // 100 - 1] for p in (50, 99))
        print(f"{case:10} {peer:6} {rev:7} {p50:7} {p99:7}")


def main(inputs=CASES, suffix=".latency"):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", action="store_true")
    args = parser.parse_args()
    if args.capture:
        if args.path.exists():
            parser.error("choose a new file")
        data = capture(inputs, suffix)
        report(data, inputs)
        with gzip.open(args.path, "xt", encoding="utf8") as output:
            json.dump(data, output, separators=(",", ":"))
    else:
        with gzip.open(args.path, "rt", encoding="utf8") as source:
            report(json.load(source), inputs)


if __name__ == "__main__":
    main()
