"""Check a shared retry budget with a large and a small call in flight."""

from concurrent.futures import ThreadPoolExecutor
import json
import subprocess
import sys
import threading

import grpc

from probe import CAP, LARGE, REQUEST, SERVICE, config

OK = b"\x0a\x02ok"
UNAVAILABLE = grpc.StatusCode.UNAVAILABLE
LOCAL = grpc.StatusCode.RESOURCE_EXHAUSTED


def official(address, settings, method, case):
    options = [("grpc.enable_retries", 1), ("grpc.service_config", settings),
               ("grpc.per_rpc_retry_buffer_size", CAP * (2 if case == "fits" else 1)),
               ("grpc.retry_buffer_size", 4 * CAP)]
    if case == "local":
        options.append(("grpc.max_send_message_length", CAP))
    with grpc.insecure_channel(address, options=options) as channel:
        unary = channel.unary_unary(f"/{SERVICE}/Probe")
        side = unary.future(b"\x0a\x01a", timeout=5)
        try:
            if method == "Prime":
                channel.unary_unary(f"/{SERVICE}/Prime")(LARGE, timeout=5)
            else:
                list(channel.unary_stream(f"/{SERVICE}/Stream")(LARGE, timeout=5))
            raise AssertionError("large request succeeded")
        except grpc.RpcError as exc:
            if case != "local":
                assert exc.details() == "scripted", exc
            code = exc.code().value[0]

        def failure(future):
            try:
                future.result()
                raise AssertionError("expected a failing probe")
            except grpc.RpcError as exc:
                assert exc.code() == UNAVAILABLE and exc.details() == "probe", exc

        failure(side)
        assert unary(b"\x0a\x01b", timeout=5) == OK
        failure(unary.future(REQUEST, timeout=5))
        assert unary(b"\x0a\x01c", timeout=5) == OK
        assert unary(b"\x0a\x01d", timeout=5) == OK
        failure(unary.future(b"\x0a\x01e", timeout=5))
        return code


def compare(method, case, native, go):
    policy = config("repeat-eof")
    # MaxAttempts must not stop the probe before the bucket reaches half.
    retry = policy["methodConfig"][0]["retryPolicy"]
    retry["maxAttempts"] = 4
    if case == "local":
        # A local send error should not consume a token even for a listed code.
        retry["retryableStatusCodes"].append("RESOURCE_EXHAUSTED")
    settings = json.dumps(policy)
    code = UNAVAILABLE if case in ("listed", "both", "fits") else grpc.StatusCode.INVALID_ARGUMENT
    lock = threading.Lock()

    def record(key, payload, context):
        headers = [v for k, v in context.invocation_metadata()
                   if k == "grpc-previous-rpc-attempts"]
        assert len(headers) <= 1, headers
        with lock:
            seen[key].append(headers[0] if headers else None)
            sizes.append(len(payload))
        # No arrival order is assumed. Local send rejection has no large handler.
        if case != "local" and key in ("large", "a"):
            gate.wait(timeout=4)

    def large(payload, context):
        assert payload == LARGE
        record("large", payload, context)
        if case in ("refusal", "both", "fits"):
            context.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        context.abort(code, "scripted")

    def small(payload, context):
        assert len(payload) == 3 and payload[:2] == b"\x0a\x01"
        key = chr(payload[2])
        record(key, payload, context)
        if key in "bcd":
            return OK
        if key == "a":
            context.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        context.abort(UNAVAILABLE, "probe")

    with ThreadPoolExecutor(max_workers=3) as pool:
        server = grpc.server(pool, options=[("grpc.max_receive_message_length", len(LARGE))])
        first = (grpc.unary_unary_rpc_method_handler if method == "Prime"
                 else grpc.unary_stream_rpc_method_handler)
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler(SERVICE, {
            method: first(large), "Probe": grpc.unary_unary_rpc_method_handler(small),
        })])
        port = server.add_insecure_port("127.0.0.1:0")
        assert port
        address = f"127.0.0.1:{port}"
        server.start()
        try:
            for client, binary in (("native", native), ("grpc-go", go), ("grpcio", None)):
                seen = {key: [] for key in ("large", "a", "b", "x", "c", "d", "e")}
                sizes = []
                gate = threading.Barrier(2)
                if binary:
                    result = int(subprocess.check_output(
                        [binary, address, settings, method, case, "overlap"], timeout=14))
                else:
                    result = official(address, settings, method, case)
                expected = LOCAL if case == "local" else code
                detail = (client, method, case, result, seen)
                assert result == expected.value[0], detail
                assert seen["large"] == ([] if case == "local" else [None]), detail
                assert all(seen[key] == [None] for key in "abcd"), detail
                # The side refusal costs one, then b credits one. Reaching
                # half of six takes three failures minus the large call's debit.
                fewer = case == "fits" or (
                    client == "native" and case in ("listed", "refusal", "both")
                )
                assert seen["x"] == ([None, "1"] if fewer else [None, "1", "2"]), detail
                assert seen["e"] == [None, "1"], detail
                print(json.dumps({
                    "method": method, "case": case, "client": client,
                    "status": result, "starts": len(sizes), "payload_bytes": sum(sizes),
                    "large": seen["large"], "side": seen["a"],
                    "probe": seen["x"], "recovery": seen["e"],
                }), flush=True)
        finally:
            server.stop(0).wait()


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: overlap.py NATIVE GO_CLIENT")
    if not __debug__ or grpc.__version__ != "1.84.0":
        raise RuntimeError("use grpcio 1.84.0 with assertions enabled")
    for method in ("Prime", "Stream"):
        for case in ("listed", "refusal", "both", "fatal", "fits", "local"):
            compare(method, case, *sys.argv[1:])
