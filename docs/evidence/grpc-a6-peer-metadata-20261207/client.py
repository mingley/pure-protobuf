"""Drive a generated native Greeter over loopback with an official grpcio channel."""
import json
import subprocess
import sys

import grpc

assert grpc.__version__ == "1.84.0"
policy = {"methodConfig": [{"name": [{"service": "helloworld.Greeter"}], "retryPolicy": {
    "maxAttempts": 5, "initialBackoff": "0.060s", "maxBackoff": "0.800s",
    "backoffMultiplier": 4, "retryableStatusCodes": ["UNAVAILABLE"]}}]}
server = subprocess.Popen([sys.argv[1]], stdout=subprocess.PIPE, text=True)
try:
    addr = server.stdout.readline().strip()
    assert addr.startswith("127.0.0.1:"), addr
    with grpc.insecure_channel(addr, options=(("grpc.enable_retries", 1),
            ("grpc.service_config", json.dumps(policy)))) as channel:
        grpc.channel_ready_future(channel).result(timeout=4)
        for kind, method in (("unary", "SayHello"), ("server-stream", "ServerHello")):
            path = "/helloworld.Greeter/" + method
            try:
                if kind == "unary":
                    channel.unary_unary(path)(b"\x0a\x01x", timeout=5)
                else:
                    list(channel.unary_stream(path)(b"\x0a\x01x", timeout=5))
                raise AssertionError("expected final UNAVAILABLE")
            except grpc.RpcError as err:
                assert err.code() == grpc.StatusCode.UNAVAILABLE and err.details() == "scripted"
finally:
    server.terminate()
    lines = server.communicate(timeout=5)[0].splitlines()
expected = [f"{shape} {index + 1} {prev}" for shape in ("unary", "server-stream")
            for index, prev in enumerate(("None", "Some(1)", "Some(2)", "Some(3)", "Some(4)"))]
assert lines == expected, lines
print("\n".join(lines))
