"""Observe A6 throttling through real client calls to an official grpcio server."""
from concurrent.futures import ThreadPoolExecutor
import json
import subprocess
import sys

import grpc

assert grpc.__version__ == "1.84.0"
# Each operation is (method, server behavior per attempt). U = UNAVAILABLE,
# I = INVALID_ARGUMENT, O = OK. A trailing ! adds -1 pushback. Repeat the
# last status for all later attempts, e.g. UO recovers on attempt two.
P, N, L = "Policy", "Plain", "Limit"
CASES = {
    "threshold": (6, 1.0, [(P, "U"), (P, "U")]),
    "policy-success": (4, 1.0, [(P, "U"), (P, "O"), (P, "O"), (P, "U")]),
    "policy-success-integer-ratio": (4, 1, [(P, "U"), (P, "O"), (P, "O"), (P, "U")]),
    "plain-success": (4, 1.0, [(P, "U"), (N, "O"), (N, "O"), (P, "U")]),
    "fatal": (4, 1.0, [(P, "I"), (P, "U")]),
    "qualifying-refusal": (4, 1.0, [(P, "U!"), (P, "U")]),
    "fatal-refusal": (4, 1.0, [(P, "I!"), (P, "U")]),
    "plain-failure": (4, 1.0, [(N, "U"), (P, "U")]),
    "plain-refusal": (4, 1.0, [(N, "U!"), (P, "U")]),
    "attempt-limit": (6, 1.0, [(L, "U"), (P, "U")]),
    "fractional": (4, 0.1, [(P, "I"), (P, "UO"), (P, "U")]),
}
STATUS = {"I": grpc.StatusCode.INVALID_ARGUMENT, "U": grpc.StatusCode.UNAVAILABLE}
SERVICE = "oracle.Throttle"


def config(tokens, ratio):
    def method(name, cap):
        return {"name": [{"service": SERVICE, "method": name}], "retryPolicy": {
            "maxAttempts": cap, "initialBackoff": "0.025s", "maxBackoff": "0.100s",
            "backoffMultiplier": 2, "retryableStatusCodes": ["UNAVAILABLE"]}}
    return {"methodConfig": [method(P, 5), method(L, 2)],
            "retryThrottling": {"maxTokens": tokens, "tokenRatio": ratio}}


def capture(name, native=None):
    tokens, ratio, calls = CASES[name]
    policy = json.dumps(config(tokens, ratio))
    seen = [[] for _ in calls]
    def handler(req, ctx):
        assert len(req) == 3 and req[:2] == b"\x0a\x01", req
        idx = req[2] - ord("a")
        _, behavior = calls[idx]
        seen[idx].append(dict(ctx.invocation_metadata()).get("grpc-previous-rpc-attempts"))
        sequence = behavior.rstrip("!")
        status = sequence[min(len(seen[idx]), len(sequence)) - 1]
        if status == "O":
            return b"\x0a\x02ok"
        if behavior.endswith("!"):
            ctx.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        ctx.abort(STATUS[status], "scripted")

    with ThreadPoolExecutor(max_workers=1) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(SERVICE, {
            method: grpc.unary_unary_rpc_method_handler(handler) for method in (P, N, L)}),))
        addr = "127.0.0.1:" + str(server.add_insecure_port("127.0.0.1:0"))
        server.start()
        try:
            if native:
                result = subprocess.check_output([native, addr, policy, *(key for key, _ in calls)],
                                                 text=True, timeout=12).splitlines()
            else:
                result = []
                with grpc.insecure_channel(addr, options=(("grpc.enable_retries", 1),
                                            ("grpc.service_config", policy))) as channel:
                    grpc.channel_ready_future(channel).result(timeout=4)
                    for idx, (method, _) in enumerate(calls):
                        try:
                            reply = channel.unary_unary(f"/{SERVICE}/{method}")(
                                b"\x0a\x01" + bytes([ord("a") + idx]), timeout=3)
                            assert reply == b"\x0a\x02ok", reply
                            result.append("OK")
                        except grpc.RpcError as err:
                            assert err.details() == "scripted", (err.code(), err.details())
                            result.append(err.code().name)
        finally:
            server.stop(0).wait()
    assert len(result) == len(calls)
    for (_, behavior), terminal, headers in zip(calls, result, seen):
        expected = behavior.rstrip("!")[min(len(headers), len(behavior.rstrip("!"))) - 1]
        assert terminal == ("OK" if expected == "O" else STATUS[expected].name)
        assert headers == [None, *(str(i) for i in range(1, len(headers)))], headers
    print(json.dumps({"case": name, "terminal": result, "previous_attempts": seen}), flush=True)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--case":
        capture(*sys.argv[2:])
    else:
        for name in CASES:
            # A new process per case prevents shared channel/server-name
            # throttlers from leaking state between independent experiments.
            subprocess.run([sys.executable, __file__, "--case", name, *sys.argv[1:]], check=True)
