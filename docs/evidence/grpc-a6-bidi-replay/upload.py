"""Compare a client upload rejected before EOF, or check the saved transcript offline."""
import argparse
import asyncio
from collections import Counter
import json
from pathlib import Path

from between import PEERS, ROUNDS, check_traffic

ARCHIVE = Path(__file__).with_name("upload.jsonl")
CASES = [("trailers", True), ("headers", True), ("trailers", False)]


def check(row, archived=False):
    peer, headers, retried = check_traffic(row)
    policy = row["policy"]
    assert type(policy) is bool and (row["failure"], policy) in CASES
    eligible = policy and not headers
    if archived:
        assert retried == (eligible and peer != "native")
    if retried:
        assert eligible and row["reply"] == "ok" and row["status"] == "OK"
    else:
        assert row["reply"] is None
        if not eligible and peer == "grpcio" and row["write"] == "internal":
            assert row["status"] in ("INTERNAL", "UNAVAILABLE")
            assert row["read_status"] in ("INTERNAL", "UNAVAILABLE")
            return
        assert row["status"] == "UNAVAILABLE"
    if peer == "grpcio":
        assert row["read_status"] == row["status"]


def cases():
    for run in range(1, ROUNDS + 1):
        for peer in PEERS:
            for failure, policy in CASES:
                yield run, peer, failure, policy


async def capture(native, go):
    import probe

    if probe.grpc.__version__ != "1.84.0":
        raise RuntimeError("use grpcio 1.84.0")
    clients = {"native": native, "grpcio": "grpcio", "grpc-go": go}
    for run, peer, failure, policy in cases():
        async with asyncio.timeout(15):
            observation = await probe.run(clients[peer], "upload", failure, policy)
        row = dict(run=run, peer=peer, **observation)
        check(row)
        print(json.dumps(row), flush=True)


def report(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    archived = path.resolve() == ARCHIVE.resolve()
    counts = Counter()
    for row, case in zip(rows, cases(), strict=True):
        assert (row["run"], row["peer"], row["failure"], row["policy"]) == case
        check(row, archived)
        attempts = row["attempts"]
        counts[row["peer"], row["failure"], row["policy"], row["write"], len(attempts),
               "".join(attempts[-1]["messages"]), row.get("read_status", "-"), row["status"]] += 1
    print("client response policy write attempts last-handler read status count")
    for key, count in sorted(counts.items()):
        print(*key, count)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("enable Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--capture", nargs=2, metavar=("NATIVE", "GO"))
    mode.add_argument("--results", type=Path, default=ARCHIVE)
    args = parser.parse_args()
    if args.capture:
        asyncio.run(capture(*args.capture))
    else:
        report(args.results)
