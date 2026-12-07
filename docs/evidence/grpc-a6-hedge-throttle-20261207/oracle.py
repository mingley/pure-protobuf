"""Observe configured unary hedges and ordinary retries on one client channel."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from functools import partial
import json
from pathlib import Path
import subprocess
import threading

import grpc

SERVICE = "oracle.Hedge"
REPLY = b"\x0a\x02ok"
CASES = {
    "inflight-threshold": (2, ("Hedge",)),
    "inflight-refusal": (4, ("Hedge",)),
    "threshold": (4, ("Hedge", "Hedge")),
    "committed-nonfatal": (4, ("Hedge", "Probe")),
    "fatal": (4, ("Hedge", "Probe")),
    "fatal-refusal": (4, ("Hedge", "Probe")),
    "nonfatal-refusal": (4, ("Hedge", "Probe")),
    "recovered": (6, ("Hedge", "Probe")),
    "cancel-loser": (4, ("Hedge", "Probe")),
}


def service_config(case, tokens):
    nonfatal = ["UNAVAILABLE"]
    if case == "cancel-loser":
        nonfatal.append("CANCELLED")
    return json.dumps({
        "methodConfig": [
            {"name": [{"service": SERVICE, "method": "Hedge"}], "hedgingPolicy": {
                "maxAttempts": 2 if case == "inflight-threshold" else 4,
                "hedgingDelay": "0.750s", "nonFatalStatusCodes": nonfatal}},
            {"name": [{"service": SERVICE, "method": "Probe"}], "retryPolicy": {
                "maxAttempts": 5, "initialBackoff": "0.025s", "maxBackoff": "0.100s",
                "backoffMultiplier": 2, "retryableStatusCodes": ["UNAVAILABLE"]}},
        ],
        "retryThrottling": {"maxTokens": tokens, "tokenRatio": 0.1},
    })


def invoke(client, address, config, calls):
    if client == "grpcio":
        result = []
        options = (("grpc.enable_retries", 1), ("grpc.service_config", config))
        with grpc.insecure_channel(address, options=options) as channel:
            grpc.channel_ready_future(channel).result(timeout=4)
            for i, method in enumerate(calls):
                try:
                    reply = channel.unary_unary(f"/{SERVICE}/{method}")(
                        b"\x0a\x01" + bytes([ord("a") + i]), timeout=5)
                    assert reply == REPLY
                    result.append("OK")
                except grpc.RpcError as error:
                    assert error.details() == "scripted", (error.code(), error.details())
                    result.append(error.code().name)
        return result
    if client == "java":
        classpath = f"{Path('classes').resolve()}:{Path('jars').resolve()}/*"
        command = ["java", "-XX:ActiveProcessorCount=2", "-cp", classpath, "HedgePeer"]
    else:
        command = [client]
    return subprocess.check_output(
        [*command, address, config, *calls], text=True, timeout=18
    ).splitlines()


def capture(case, client):
    tokens, calls = CASES[case]
    attempts = [[] for _ in calls]
    original_open = threading.Event()
    cancelled = threading.Event()

    def handler(method, request, context):
        assert len(request) == 3 and request[:2] == b"\x0a\x01", request
        call = request[-1] - ord("a")
        assert 0 <= call < len(calls) and calls[call] == method
        previous = dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts")
        attempts[call].append(previous)
        number = 1 if previous is None else int(previous) + 1

        if method == "Probe":
            if case == "cancel-loser":
                assert cancelled.wait(2), "winner did not cancel the other attempt"
            context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")

        if case.startswith("inflight-") or case == "cancel-loser":
            if number == 1:
                assert context.add_callback(cancelled.set)
                original_open.set()
                assert cancelled.wait(8), "original attempt remained open"
                return REPLY  # This attempt has already been cancelled.
            assert original_open.wait(2), "missing original attempt"
            if case == "cancel-loser":
                return REPLY

        if case == "recovered":
            if number == 3:
                return REPLY
            if number == 2:
                context.set_trailing_metadata((("grpc-retry-pushback-ms", "25"),))
        if case == "committed-nonfatal":
            context.send_initial_metadata((("x-committed", "yes"),))
        if case.endswith("-refusal"):
            context.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        code = grpc.StatusCode.INVALID_ARGUMENT if case.startswith("fatal") else grpc.StatusCode.UNAVAILABLE
        context.abort(code, "scripted")

    with ThreadPoolExecutor(max_workers=6) as pool:
        server = grpc.server(pool)
        handlers = {
            name: grpc.unary_unary_rpc_method_handler(partial(handler, name))
            for name in ("Probe", "Hedge")
        }
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(SERVICE, handlers),))
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            result = invoke(client, f"127.0.0.1:{port}", service_config(case, tokens), calls)
            if case.startswith("inflight-"):
                assert cancelled.wait(2), "original still open after call terminated"
        finally:
            server.stop(0).wait()
    assert len(result) == len(calls)
    for values in attempts:
        assert values and set(values) == {None, *(str(i) for i in range(1, len(values)))}, values
    print(json.dumps({"case": case, "terminal": result, "previous_attempts": attempts,
                      "loser_cancelled": cancelled.is_set()}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", help="native binary path, java or grpcio")
    parser.add_argument("--case", choices=CASES)
    args = parser.parse_args()
    assert grpc.__version__ == "1.84.0"
    for case in [args.case] if args.case else CASES:
        if args.client == "grpcio" and (case.startswith("inflight-") or case == "cancel-loser"):
            continue  # These require a second hedged attempt.
        capture(case, args.client)
