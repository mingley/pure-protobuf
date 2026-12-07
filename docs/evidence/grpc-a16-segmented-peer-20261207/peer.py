"""Compare native binary logs with application payloads received and sent by grpcio."""

from ast import literal_eval
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import threading

import grpc


assert grpc.__version__ == "1.84.0"
repo = Path(sys.argv[1]).resolve()
schema_root = repo / "tests/frontend_corpus/proto/grpc"
methods = ("Upload", "UploadDeadline", "Echo")
caps = ("full", "5", "0")
wire = []
lock = threading.Lock()
reply = b"\x0a\x04peer"


def handler(method):
    streaming = method != "Echo"

    def serve(items, context):
        requests = list(items) if streaming else [items]
        expected = [b"\x0a\x03one", b"\x0a\x05abcde"] if streaming else [b"\x0a\x05abcde"]
        assert requests == expected
        with lock:
            wire.append((method, requests, reply))
        return reply

    if streaming:
        return grpc.stream_unary_rpc_method_handler(serve)
    return grpc.unary_unary_rpc_method_handler(serve)


with ThreadPoolExecutor(max_workers=1) as pool:
    server = grpc.server(pool)
    handlers = {method: handler(method) for method in methods}
    server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler("segment.Peer", handlers)])
    port = server.add_insecure_port("127.0.0.1:0")
    assert port > 0
    server.start()
    try:
        output = subprocess.check_output(["./native", f"127.0.0.1:{port}"], text=True, timeout=15)
    finally:
        server.stop(0).wait()

records = defaultdict(list)
for line in output.splitlines():
    cap, method, direction, length, hex_data, truncation, encoded = line.split("\t")
    data = bytes.fromhex(hex_data)
    truncated = truncation == "true"
    entry = subprocess.check_output(
        [
            "protoc", f"-I{schema_root}", "-I" + os.environ["PROTO_INCLUDE"],
            "--decode=grpc.binarylog.v1.GrpcLogEntry", "grpc/binlog/v1/binarylog.proto",
        ],
        input=bytes.fromhex(encoded),
    ).decode()
    event = "EVENT_TYPE_CLIENT_MESSAGE" if direction == "tx" else "EVENT_TYPE_SERVER_MESSAGE"
    assert f"type: {event}" in entry.splitlines()
    assert "logger: LOGGER_CLIENT" in entry.splitlines()
    message = re.search(r"^message \{\n(.*?)^\}", entry, re.M | re.S)[1]
    assert int(re.search(r"length: (\d+)", message)[1]) == int(length)
    text_data = re.search(r'^  data: (".*")$', message, re.M)
    decoded_data = literal_eval("b" + text_data[1]) if text_data else b""
    assert decoded_data == data
    assert ("payload_truncated: true" in entry.splitlines()) == truncated
    records[cap, method, direction].append((int(length), data, truncated))

assert len(wire) == len(caps) * len(methods)
for index, (method, sent, received) in enumerate(wire):
    cap = caps[index // len(methods)]
    assert method == methods[index % len(methods)]
    result = {"cap": cap, "method": method}
    for direction, payloads in [("tx", sent), ("rx", [received])]:
        actual = records.pop((cap, method, direction))
        result[direction] = []
        for payload, (length, data, truncated) in zip(payloads, actual, strict=True):
            prefix = payload if cap == "full" else payload[:int(cap)]
            assert (length, data, truncated) == (len(payload), prefix, len(prefix) < len(payload))
            result[direction].append({
                "grpcio_payload": payload.hex(), "log_length": length,
                "log_data": data.hex(), "truncated": truncated,
            })
    print(json.dumps(result, separators=(",", ":")))
assert not records
print(f"{len(wire)} RPCs, {len(output.splitlines())} native records checked", file=sys.stderr)
