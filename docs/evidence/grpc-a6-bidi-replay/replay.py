"""Check the saved attempt transcripts without a network or third-party packages."""
import json
from pathlib import Path

CASES = [(p, f, True) for p in ("closed", "open") for f in ("trailers", "headers", "message")]
CASES += [(p, "trailers", False) for p in ("closed", "open")]
PEERS = ("native", "native-complete", "native-open", "grpcio", "grpc-go")


def check(row):
    producer, failure, attempts = row["producer"], row["failure"], row["attempts"]
    recovered = len(attempts) == 2
    assert len(attempts) in (1, 2)
    if recovered:
        assert row["policy"] and failure == "trailers"
    for i, attempt in enumerate(attempts):
        assert attempt["previous"] == ("1" if i else None)
        assert attempt["messages"] == ["a", "b"]
        assert attempt["half_closed"] is (producer == "closed")
        assert attempt["response"] == {
            "trailers": ["terminal"],
            "headers": ["headers", "terminal"],
            "message": ["headers", "data", "terminal"],
        }["message" if i else failure], attempt
    expected = {"trailers": [], "headers": ["headers"], "message": ["early"]}
    assert row["published"] == (["ok"] if recovered else expected[failure])
    assert row["status"] == ("OK" if recovered else "UNAVAILABLE")


def load(peer):
    path = Path(__file__).with_name(peer + ".jsonl")
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    assert [(r["producer"], r["failure"], r["policy"]) for r in rows] == CASES
    for row in rows:
        check(row)
        # Freeze the observed baseline here. The live probe accepts a new
        # recovery so the transcript diff can show a later implementation.
        supports_retry = peer in ("grpcio", "grpc-go", "native-open") or (
            peer == "native-complete" and row["producer"] == "closed"
        )
        retried = supports_retry and row["policy"] and row["failure"] == "trailers"
        assert len(row["attempts"]) == (2 if retried else 1)
        headers = row["failure"] != "trailers" or retried
        if peer in ("native", "native-complete", "native-open"):
            assert row["initial"] == ("stream-returned" if headers else "call-error")
        if peer == "grpc-go":
            assert row["initial"] == ("header-returned" if headers else "nil-header")
        if peer == "grpcio":
            assert row["initial"] == ("metadata-returned" if row["failure"] == "headers" else "empty-metadata")
    return rows


def outcome(row):
    return f'{len(row["attempts"])} {row["status"]}'


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("enable Python assertions")
    print("sender failure policy | native (GF-07c) | native (GF-07d) | native (GF-07f) | grpcio | grpc-go")
    for rows in zip(*(load(peer) for peer in PEERS), strict=True):
        row = rows[0]
        print(row["producer"], row["failure"], "on" if row["policy"] else "off",
              "|", " | ".join(map(outcome, rows)))
