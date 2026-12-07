"""Observe an official grpcio server's attempts for timeout-only retry policies."""
import json
import os
import subprocess
import sys
import threading
from concurrent.futures import ThreadPoolExecutor

import grpc

SERVICE = "oracle.Hedge"
REQUEST = b"\x0a\x01a"
REPLY = b"\x0a\x02ok"
CASES = (
    ("empty", "stall"), ("empty", "prompt"), ("listed", "prompt"),
    ("absent", "stall"), ("no-timeout", "prompt"), ("malformed", "prompt"),
)


def config(form):
    policy = {
        "maxAttempts": 2, "initialBackoff": "0.005s", "maxBackoff": "0.005s",
        "backoffMultiplier": 1,
    }
    if form != "no-timeout":
        policy["perAttemptRecvTimeout"] = "0.15s"
    if form != "absent":
        policy["retryableStatusCodes"] = {
            "listed": ["UNAVAILABLE"], "malformed": "UNAVAILABLE"
        }.get(form, [])
    return json.dumps({"methodConfig": [{
        "name": [{"service": SERVICE, "method": "Probe"}], "retryPolicy": policy,
    }]})


def invoke(client, address, document):
    if client in ("grpcio-default", "grpcio-enabled"):
        options = [("grpc.enable_retries", 1), ("grpc.service_config", document)]
        if client == "grpcio-enabled":
            options.append(("grpc.experimental.enable_hedging", 1))
        with grpc.insecure_channel(address, options=options) as channel:
            try:
                response = channel.unary_unary("/oracle.Hedge/Probe")(REQUEST, timeout=3)
            except grpc.RpcError as exc:
                return exc.code().name
            assert response == REPLY
            return "OK"
    command = (
        ["java", "-XX:ActiveProcessorCount=1", "-cp", os.environ["HEDGE_PEER_CP"], "HedgePeer"]
        if client == "java" else [client]
    )
    proc = subprocess.run([*command, address, document, "Probe"], text=True,
                          capture_output=True, timeout=8)
    if proc.returncode:
        assert client == "java" and "Default config is invalid" in proc.stderr, proc.stderr
        return "CLIENT_REJECTED"
    result = proc.stdout.strip()
    if result.startswith("CONFIG_REJECTED "):
        assert "retryableStatusCodes" in result
        return "CLIENT_REJECTED"
    assert result in ("OK", "UNAVAILABLE"), (result, proc.stderr)
    return result


def observe(client, form, behavior):
    previous = []
    lock = threading.Lock()

    def handler(request, context):
        assert request == REQUEST
        with lock:
            first = not previous
            previous.append(dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts"))
        if first:
            if behavior == "stall":
                # No ordinary headers. A caller that never cancels still
                # receives the scripted failure within the overall deadline.
                cancelled = threading.Event()
                context.add_callback(cancelled.set)
                cancelled.wait(0.8)
            context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")
        return REPLY

    with ThreadPoolExecutor(max_workers=3) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler(
            SERVICE, {"Probe": grpc.unary_unary_rpc_method_handler(handler)}
        )])
        port = server.add_insecure_port("127.0.0.1:0")
        assert port > 0
        server.start()
        try:
            status = invoke(client, f"127.0.0.1:{port}", config(form))
        finally:
            server.stop(0).wait()
    assert previous in ([], [None], [None, "1"])
    assert (status in ("CLIENT_REJECTED", "INVALID_ARGUMENT")) == (not previous)
    return {"form": form, "behavior": behavior, "status": status, "previous": previous}


if __name__ == "__main__":
    assert grpc.__version__ == "1.84.0"
    for form, behavior in CASES:
        print(json.dumps(observe(sys.argv[1], form, behavior)), flush=True)
