"""Measure retry budget with the next small RPC after a single oversized send."""

from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess
import sys
import threading

import grpc

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "grpc-a6-stream-throttle-20261207"))
from oracle import REQUEST, SERVICE, config

CAP = 4 * 1024 * 1024
LARGE = b"\x0a\xfc\xff\xff\x01" + b"x" * (CAP - 4)


def official(address, settings, method, fits):
    options = [("grpc.enable_retries", 1), ("grpc.service_config", settings),
               ("grpc.per_rpc_retry_buffer_size", 2 * CAP if fits else CAP),
               ("grpc.retry_buffer_size", 4 * CAP)]
    with grpc.insecure_channel(address, options=options) as channel:
        try:
            if method == "Prime":
                channel.unary_unary(f"/{SERVICE}/Prime")(LARGE, timeout=5)
            else:
                list(channel.unary_stream(f"/{SERVICE}/Stream")(LARGE, timeout=5))
            raise AssertionError("expected a rejection")
        except grpc.RpcError as exc:
            assert exc.details() == "scripted"
            code = exc.code().value[0]
        try:
            channel.unary_unary(f"/{SERVICE}/Probe")(REQUEST, timeout=5)
            raise AssertionError("probe unexpectedly succeeded")
        except grpc.RpcError as exc:
            assert exc.code() == grpc.StatusCode.UNAVAILABLE and exc.details() == "probe"
        return code


def observe(client, method, case):
    code = grpc.StatusCode.UNAVAILABLE if case in ("listed", "both", "fits") else grpc.StatusCode.INVALID_ARGUMENT
    seen = {"first": [], "probe": []}
    lock = threading.Lock()

    def record(key, payload, context):
        assert payload == (LARGE if key == "first" else REQUEST)
        with lock:
            seen[key].append(dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts"))

    def reject(payload, context):
        record("first", payload, context)
        if case in ("refusal", "both", "fits"):
            context.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        context.abort(code, "scripted")

    def probe(payload, context):
        record("probe", payload, context)
        context.abort(grpc.StatusCode.UNAVAILABLE, "probe")

    settings = json.dumps(config("repeat-eof"))  # Six tokens, at most three attempts.
    with ThreadPoolExecutor(max_workers=3) as pool:
        server = grpc.server(pool, options=[("grpc.max_receive_message_length", CAP + 1)])
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler(SERVICE, {
            "Prime": grpc.unary_unary_rpc_method_handler(reject),
            "Stream": grpc.unary_stream_rpc_method_handler(reject),
            "Probe": grpc.unary_unary_rpc_method_handler(probe),
        })])
        port = server.add_insecure_port("127.0.0.1:0")
        assert port
        server.start()
        try:
            address = f"127.0.0.1:{port}"
            if client == "grpcio":
                result = official(address, settings, method, case == "fits")
            else:
                result = int(subprocess.check_output(
                    [client, address, settings, method, case], text=True, timeout=14
                ))
        finally:
            server.stop(0).wait()
    assert result == code.value[0] and seen["first"] == [None], seen
    assert seen["probe"] in ([None], [None, "1"], [None, "1", "2"]), seen
    return dict(method=method, case=case, **seen)


if __name__ == "__main__":
    assert len(LARGE) == CAP + 1 and grpc.__version__ == "1.84.0"
    for method in ("Prime", "Stream"):
        for case in ("listed", "refusal", "fatal", "both", "fits"):
            print(json.dumps(observe(sys.argv[1], method, case)), flush=True)
