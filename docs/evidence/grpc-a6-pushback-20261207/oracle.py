"""Official grpcio server, with either its own or a supplied native TCP client."""
import argparse
import concurrent.futures
import json
import subprocess
import time

import grpc

assert grpc.__version__ == "1.84.0"
config = {"methodConfig": [{"name": [{"service": "oracle.Retry"}], "retryPolicy": {
    "maxAttempts": 5, "initialBackoff": "0.060s", "maxBackoff": "0.800s",
    "backoffMultiplier": 4, "retryableStatusCodes": ["UNAVAILABLE"]}}]}


def official_client(addr, kind):
    with grpc.insecure_channel(addr, options=(
            ("grpc.enable_retries", 1), ("grpc.service_config", json.dumps(config)))) as channel:
        grpc.channel_ready_future(channel).result(timeout=4)
        try:
            if kind == "unary":
                channel.unary_unary("/oracle.Retry/Call")(b"x", timeout=5)
            else:
                list(channel.unary_stream("/oracle.Retry/Call")(b"x", timeout=5))
        except grpc.RpcError as err:
            return err.code().name
        raise AssertionError("expected terminal failure")


def capture(kind, push_ms, native, succeeds, check_counts):
    attempts = []

    def handle(request, context):
        assert request == (b"\x0a\x01x" if native else b"x")
        counts = [value for key, value in context.invocation_metadata()
                  if key == "grpc-previous-rpc-attempts"]
        assert len(counts) <= 1, counts
        previous = counts[0] if counts else None
        attempts.append((time.monotonic_ns(), previous))
        if succeeds and len(attempts) == 5:
            return b"\x0a\x02ok"
        if len(attempts) == 2:
            context.set_trailing_metadata((("grpc-retry-pushback-ms", str(push_ms)),))
        context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")

    def stream(request, context):
        yield handle(request, context)

    handler = (grpc.unary_unary_rpc_method_handler(handle) if kind == "unary"
               else grpc.unary_stream_rpc_method_handler(stream))
    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as executor:
        server = grpc.server(executor)
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(
            "oracle.Retry", {"Call": handler}),))
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        addr = f"127.0.0.1:{port}"
        try:
            if native:
                terminal = subprocess.check_output(
                    [native, addr, kind, json.dumps(config)], text=True, timeout=8).strip()
            else:
                terminal = official_client(addr, kind)
        finally:
            server.stop(0).wait()
    previous = [value for _, value in attempts]
    if not native and push_ms == 0 and terminal == "DEADLINE_EXCEEDED":
        assert previous == [None, "1"], previous
    else:
        assert terminal == ("OK" if succeeds else "UNAVAILABLE"), terminal
        assert len(previous) == 5, previous
        if not native or check_counts:
            assert previous == [None, "1", "2", "3", "4"], previous
    gaps = [(b[0] - a[0]) / 1e6 for a, b in zip(attempts, attempts[1:])]
    print(json.dumps({"shape": kind, "pushback_ms": push_ms, "terminal": terminal,
                      "previous_attempts": previous,
                      "arrival_ms": [round(gap, 3) for gap in gaps]}), flush=True)


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("native_client", nargs="?")
parser.add_argument("--check-native-counts", action="store_true")
args = parser.parse_args()
for shape in ("unary", "server-stream"):
    for push in (25, 0):
        for recovered in ((False, True) if args.native_client else (False,)):
            capture(shape, push, args.native_client, recovered, args.check_native_counts)
