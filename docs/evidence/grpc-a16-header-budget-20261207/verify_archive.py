"""Compare each archive log with the budget fixture and the connected grpcio socket."""
import argparse
import collections
import gzip
import json
import os
from pathlib import Path
import re
import subprocess

from decode import decode
from verify import complete, truncate

HERE = Path(__file__).resolve().parent
SCHEMA = Path(os.environ["REPO"]) / "tests/frontend_corpus/proto/grpc"

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("capture", nargs="?", type=Path, default=HERE / "archive-da138ab.jsonl.gz")
with gzip.open(parser.parse_args().capture, "rt") as stream:
    records = [json.loads(line) for line in stream]
with gzip.open(HERE / "records.json.gz", "rt") as stream:
    reference = json.load(stream)["native-after"]

assert len(records) == len(reference) == 66
peers = collections.Counter()
for row, original in zip(records, reference):
    actual = decode(row["cap"], row["entry"])
    assert row["mode"] == original["mode"]
    assert actual == decode(original["cap"], original["entry"])
    pairs = complete("native-after", row["mode"], actual["type"])
    assert (actual["metadata"], actual["truncated"]) == truncate("native-after", row["cap"], pairs)

    wire = subprocess.check_output([
        "protoc", "-I" + str(SCHEMA), "-I" + os.environ["PROTO_INCLUDE"],
        "--decode=grpc.binarylog.v1.GrpcLogEntry", "grpc/binlog/v1/binarylog.proto",
    ], input=bytes.fromhex(row["entry"])).decode()
    observed = re.findall(r"^peer \{\n(.*?)\n\}", wire, re.M | re.S)
    first = "CLIENT_HEADER" if row["mode"] == "server" else "SERVER_HEADER"
    assert len(observed) == int(actual["type"] == first)
    if observed:
        peer, = observed
        assert "type: TYPE_IPV4" in peer and 'address: "127.0.0.1"' in peer
        port = int(re.search(r"ip_port: (\d+)", peer)[1])
        assert port > 0
        if actual["logger"] == "CLIENT":
            assert port == row["bound"]
        peers[actual["logger"]] += 1

assert peers == {"CLIENT": 15, "SERVER": 7}
print("66 binary log records verified across 15 native-client and 7 native-server calls")
