"""Decode each binary log entry with the pinned grpc-proto schema."""
import ast
import json
import os
import re
import subprocess
import sys
from pathlib import Path


def decode(cap, record):
    schema = Path(os.environ["REPO"]) / "tests/frontend_corpus/proto/grpc"
    text = subprocess.check_output([
        "protoc", "-I" + str(schema), "-I" + os.environ["PROTO_INCLUDE"],
        "--decode=grpc.binarylog.v1.GrpcLogEntry", "grpc/binlog/v1/binarylog.proto",
    ], input=bytes.fromhex(record)).decode()
    entries = []
    for key, data in re.findall(r'entry \{\s*key: "([^"]+)"\s*(?:value: (".*?")\s*)?\}', text):
        entries.append([key, ast.literal_eval("b" + data).hex() if data else ""])
    return {
        "cap": cap, "type": re.search("^type: EVENT_TYPE_(.+)$", text, re.M)[1],
        "logger": re.search("^logger: LOGGER_(.+)$", text, re.M)[1],
        "metadata": entries, "truncated": "payload_truncated: true" in text,
    }


if __name__ == "__main__":
    for line in sys.stdin:
        row = json.loads(line)
        result = decode(row["cap"], row["entry"])
        if "mode" in row:
            result["mode"] = row["mode"]
        print(json.dumps(result, separators=(",", ":")))
