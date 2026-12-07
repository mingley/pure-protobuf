"""Observe the shared retry bucket using a subsequent unary probe on the same channel."""
from concurrent.futures import ThreadPoolExecutor
import json
import subprocess
import sys
import threading

import grpc

assert grpc.__version__ == "1.84.0"
CASES = ("control", "held", "ok", "plain-ok", "fatal", "qualifying", "abandon",
         "high-fatal", "high-qualifying", "high-refusal", "repeat-eof")
REQUEST, REPLY = b"\x0a\x01x", b"\x0a\x02ok"
SERVICE = "oracle.End"


def config(mode):
    rp = {"maxAttempts": 3, "initialBackoff": "0.025s", "maxBackoff": "0.100s",
          "backoffMultiplier": 2, "retryableStatusCodes": ["UNAVAILABLE"]}
    tokens, ratio = (6, 1.0) if mode == "repeat-eof" else (4, 2.0)
    return {"methodConfig": [{"name": [{"service": SERVICE, "method": key}
                            for key in ("Prime", "Probe", "Stream")], "retryPolicy": rp}],
            "retryThrottling": {"maxTokens": tokens, "tokenRatio": ratio}}


def official(ch, mode, primes):
    def unary(key):
        return ch.unary_unary(f"/{SERVICE}/{key}")(REQUEST, timeout=5)
    def probe():
        try:
            assert unary("Probe") == REPLY
            return "OK"
        except grpc.RpcError as exc:
            assert exc.code() == grpc.StatusCode.UNAVAILABLE and exc.details() == "scripted"
            return "UNAVAILABLE"

    for _ in range(primes):
        try:
            unary("Prime")
            raise AssertionError("prime must fail")
        except grpc.RpcError as exc:
            assert exc.code() == grpc.StatusCode.UNAVAILABLE
    if mode == "control":
        return probe()
    key = "Plain" if mode == "plain-ok" else "Stream"
    call = ch.unary_stream(f"/{SERVICE}/{key}")(REQUEST, timeout=5)
    assert dict(call.initial_metadata())["x-stage"] == "opened"
    assert next(call) == REPLY
    if mode == "held":
        result = probe()
        assert call.cancel()
        return result
    if mode == "abandon":
        assert call.cancel()
    elif mode in ("ok", "plain-ok", "repeat-eof"):
        assert list(call) == [] and call.code() == grpc.StatusCode.OK
        if mode == "repeat-eof":
            assert list(call) == [] and call.code() == grpc.StatusCode.OK
    else:
        try:
            next(call)
            raise AssertionError("expected terminal stream failure")
        except grpc.RpcError as exc:
            want = grpc.StatusCode.INVALID_ARGUMENT if mode.endswith("fatal") else grpc.StatusCode.UNAVAILABLE
            assert exc.code() == want and exc.details() == "stream-terminal"
    return probe()


def capture(mode, native=None):
    primes = 0 if mode.startswith("high-") else (3 if mode == "repeat-eof" else 1)
    policy = json.dumps(config(mode))
    client_mode = "high-fatal" if mode == "high-refusal" else mode
    cancelled = threading.Event()
    previous = {"prime": [], "stream": [], "probe": []}
    cancel_at_probe = []
    def entry(key, req, ctx):
        assert req == REQUEST, req
        previous[key].append(dict(ctx.invocation_metadata()).get("grpc-previous-rpc-attempts"))

    def prime(req, ctx):
        entry("prime", req, ctx)
        ctx.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        ctx.abort(grpc.StatusCode.UNAVAILABLE, "prime")

    def probe(req, ctx):
        entry("probe", req, ctx)
        if mode == "held":
            assert not cancelled.is_set(), "stream terminated before unary probe"
        if mode == "abandon":
            cancel_at_probe.append(cancelled.wait(timeout=1))
        if len(previous["probe"]) == 1:
            ctx.abort(grpc.StatusCode.UNAVAILABLE, "scripted")
        return REPLY

    def stream(req, ctx):
        entry("stream", req, ctx)
        if mode in ("held", "abandon"):
            assert ctx.add_callback(cancelled.set)
        ctx.send_initial_metadata((("x-stage", "opened"),))
        yield REPLY
        if mode in ("held", "abandon"):
            assert cancelled.wait(timeout=6), "server gate timed out"
        elif mode not in ("ok", "plain-ok", "repeat-eof"):
            if mode == "high-refusal":
                ctx.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
            code = grpc.StatusCode.INVALID_ARGUMENT if client_mode.endswith("fatal") else grpc.StatusCode.UNAVAILABLE
            ctx.abort(code, "stream-terminal")

    with ThreadPoolExecutor(max_workers=3) as executor:
        server = grpc.server(executor)
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(SERVICE, {
            "Prime": grpc.unary_unary_rpc_method_handler(prime),
            "Probe": grpc.unary_unary_rpc_method_handler(probe),
            "Stream": grpc.unary_stream_rpc_method_handler(stream),
            "Plain": grpc.unary_stream_rpc_method_handler(stream)}),))
        addr = "127.0.0.1:" + str(server.add_insecure_port("127.0.0.1:0"))
        server.start()
        try:
            if native:
                result = subprocess.check_output([native, addr, client_mode, policy, str(primes)],
                                                 text=True, timeout=12).strip()
            else:
                with grpc.insecure_channel(addr, options=(("grpc.enable_retries", 1),
                                            ("grpc.service_config", policy))) as ch:
                    grpc.channel_ready_future(ch).result(timeout=4)
                    result = official(ch, client_mode, primes)
        finally:
            server.stop(0).wait()
    if mode == "abandon":
        assert cancel_at_probe and all(cancel_at_probe), "server did not observe cancellation"
    assert previous["prime"] == [None] * primes
    assert previous["stream"] == ([] if mode == "control" else [None])
    assert previous["probe"] == ([None, "1"] if result == "OK" else [None])
    print(json.dumps({"case": mode, "probe_status": result, "previous_attempts": previous,
                      "cancel_seen_at_probe": cancel_at_probe}), flush=True)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--case":
        capture(*sys.argv[2:])
    else:
        for case in CASES:
            subprocess.run([sys.executable, __file__, "--case", case, *sys.argv[1:]], check=True)
