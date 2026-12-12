"""Check third-write transcripts offline, or capture them with the three public drivers."""
import argparse
import asyncio
from collections import Counter
import json
from pathlib import Path

PEERS = ("native", "grpcio", "grpc-go")
CASES = [(peer, failure) for peer in PEERS for failure in ("trailers", "headers")]
ROUNDS = 5
ARCHIVE = Path(__file__).with_name("between.jsonl")
OPEN_SENDER = ARCHIVE.with_name("between-open.jsonl")


def position(times, marker):
    """Bound the client's marker relative to replacement HEADERS at the relay."""
    # The client sampled its origin after B was released but before the
    # server received b. Use durations, never the epochs of different clocks.
    earliest = max(times["release_c"], times[marker])
    latest = times["received_b"] + times[marker]
    assert earliest <= latest
    head = times.get("replacement")
    if head is None:
        return "absent"
    if latest < head:
        return "before"
    if earliest > head:
        return "after"
    return "ambiguous"


def check_traffic(row):
    peer, failure, attempts = row["peer"], row["failure"], row["attempts"]
    assert (peer, failure) in CASES and len(attempts) in (1, 2)
    headers, retried = failure == "headers", len(attempts) == 2
    assert row["write"] in {
        "native": ("accepted", "cancelled"),
        "grpcio": ("accepted", "finished", "internal", "unavailable"),
        "grpc-go": ("accepted", "eof"),
    }[peer]
    assert ("read_status" in row) == (peer == "grpcio")
    first = attempts[0]
    assert first["previous"] is None and first["messages"] == ["a", "b"]
    assert first["wire"] in ("ab", "abc")
    trace = ["headers", "terminal"] if headers else ["terminal"]
    if first["wire"] == "abc":
        trace.append("c")
    assert first["trace"] in (trace, trace + ["end"])
    if retried:
        assert not headers and row["write"] == "accepted"
        assert attempts[1] == dict(previous="1", messages=["a", "b", "c"], wire="abc",
                                   trace=["c", "end", "headers", "data", "terminal"])
    return peer, headers, retried


def check(row, archived=False):
    peer, headers, retried = check_traffic(row)
    if archived:
        assert retried == (peer != "native" and not headers)
    if peer == "grpcio":
        if headers and row["write"] == "internal":
            assert row["read_status"] in ("INTERNAL", "UNAVAILABLE")
        else:
            assert row["read_status"] == row["status"]
    t = row["ns"]
    assert all(type(v) is int for v in t.values())
    assert 0 < t["received_b"] <= t["release_c"] and 0 <= t["start"] <= t["finish"]
    assert ("replacement" in t) == retried
    assert row["initial"] == {
        "native": "stream-returned" if headers or retried else "call-error",
        "grpcio": "metadata-returned" if headers else "empty-metadata",
        "grpc-go": "header-returned" if headers or retried else "nil-header",
    }[peer]
    if retried:
        assert t["replacement"] >= t["received_b"]
        assert row["published"] == ["ok"] and row["status"] == "OK"
    else:
        assert row["published"] == (["headers"] if headers else [])
        if row["status"] == "INTERNAL":
            assert peer == "grpcio" and headers and row["write"] == "internal"
        else:
            assert row["status"] == "UNAVAILABLE"
    return position(t, "start"), position(t, "finish")


async def capture(native, go):
    import probe

    if probe.grpc.__version__ != "1.84.0":
        raise RuntimeError("use grpcio 1.84.0")
    clients = {"native": native, "grpcio": "grpcio", "grpc-go": go}
    for run in range(1, ROUNDS + 1):
        for peer, failure in CASES:
            async with asyncio.timeout(15):
                result = await probe.run(clients[peer], "late", failure, True)
            row = dict(run=run, peer=peer, **result)
            check(row)
            print(json.dumps(row), flush=True)


def report(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    assert [(r["run"], r["peer"], r["failure"]) for r in rows] == [
        (run, peer, failure) for run in range(1, ROUNDS + 1) for peer, failure in CASES
    ]
    original = path.resolve() == ARCHIVE.resolve()
    resumed = path.resolve() == OPEN_SENDER.resolve()
    counts = Counter()
    for row in rows:
        start, finish = check(row, original)
        if resumed:
            assert len(row["attempts"]) == (2 if row["failure"] == "trailers" else 1)
        attempts = row["attempts"]
        counts[row["peer"], row["failure"], row["write"], attempts[0]["wire"],
               start, finish, len(attempts), row.get("read_status", "-"), row["status"]] += 1
    print("client response write wire1 start finish attempts read status count")
    for outcome, count in sorted(counts.items()):
        print(*outcome, count)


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
