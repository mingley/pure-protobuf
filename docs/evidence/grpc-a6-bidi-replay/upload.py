"""Compare a client upload rejected before EOF, or check the saved transcript offline."""
import argparse
import asyncio
from collections import Counter
import json
from pathlib import Path

from between import PEERS, ROUNDS, check_traffic

ARCHIVE = Path(__file__).with_name("upload.jsonl")
RESUMED = ARCHIVE.with_name("upload-open.jsonl")
IDLE = ARCHIVE.with_name("upload-idle.jsonl")
CASES = [("trailers", True), ("headers", True), ("trailers", False)]


def check(row, archived=False):
    peer, headers, retried = check_traffic(row)
    policy = row["policy"]
    assert type(policy) is bool and (row["failure"], policy) in CASES
    eligible = policy and not headers
    if archived:
        assert retried == (eligible and peer != "native")
    if "idle_ns" in row:
        assert eligible
        ns = row["idle_ns"]
        assert all(type(v) is int for v in ns.values())
        assert ns["release_c"] >= 250_000_000
        if retried:
            assert 0 <= ns["replacement"] <= ns["prefix_read"]
        else:
            assert set(ns) == {"release_c"}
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


def cases(idle):
    for run in range(1, ROUNDS + 1):
        for peer in PEERS:
            for failure, policy in ([("trailers", True)] if idle else CASES):
                yield run, peer, failure, policy


async def capture(native, go, *, idle=False):
    import probe

    if probe.grpc.__version__ != "1.84.0":
        raise RuntimeError("use grpcio 1.84.0")
    clients = {"native": native, "grpcio": "grpcio", "grpc-go": go}
    for run, peer, failure, policy in cases(idle):
        async with asyncio.timeout(15):
            observation = await probe.run(clients[peer], "upload", failure, policy, idle=idle)
        row = dict(run=run, peer=peer, **observation)
        check(row)
        print(json.dumps(row), flush=True)


def report(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    archived = path.resolve() == ARCHIVE.resolve()
    current = path.resolve() in (RESUMED.resolve(), IDLE.resolve())
    idle = "idle_ns" in rows[0]
    if archived or current:
        assert idle == (path.resolve() == IDLE.resolve())
    counts = Counter()
    for row, case in zip(rows, cases(idle), strict=True):
        assert (row["run"], row["peer"], row["failure"], row["policy"]) == case
        assert ("idle_ns" in row) == idle
        check(row, archived)
        attempts = row["attempts"]
        if current:
            assert (len(attempts) == 2) == (row["policy"] and row["failure"] == "trailers")
        if idle:
            ns = row["idle_ns"]
            early = tuple(ns.get(k, ns["release_c"]) < ns["release_c"]
                          for k in ("replacement", "prefix_read"))
            counts[row["peer"], *early, len(attempts), row["status"]] += 1
        else:
            counts[row["peer"], row["failure"], row["policy"], row["write"], len(attempts),
                   "".join(attempts[-1]["messages"]), row.get("read_status", "-"), row["status"]] += 1
    if idle:
        print("client replacement-before-c prefix-read-before-c attempts status count")
    else:
        print("client response policy write attempts last-handler read status count")
    for key, count in sorted(counts.items()):
        print(*key, count)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("enable Python assertions")
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--capture", nargs=2, metavar=("NATIVE", "GO"))
    mode.add_argument("--capture-idle", nargs=2, metavar=("NATIVE", "GO"))
    mode.add_argument("--results", type=Path, default=ARCHIVE)
    args = parser.parse_args()
    if args.capture_idle:
        asyncio.run(capture(*args.capture_idle, idle=True))
    elif args.capture:
        asyncio.run(capture(*args.capture))
    else:
        report(args.results)
