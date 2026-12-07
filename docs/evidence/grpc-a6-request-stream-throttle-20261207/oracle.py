"""Observe an upload or bidirectional response using a second same-channel unary retry probe."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import threading

import grpc

assert grpc.__version__ == "1.84.0"
MODES = ["ok", "plain-ok", "fatal", "qualifying", "refusal", "plain-refusal", "held", "cancel",
         "trailers-qualifying", "trailers-refusal", "trailers-ok", "hedge-qualifying", "trailers-once-ok"]
SERVICE = "oracle.Input"
REPLY = b"\x0a\x02ok"
PARTS = [b"\x0a\x01a", b"\x0a\x01b"]
UNARY = b"\x0a\x01u"


def grpcio_client(address, sync, shape, mode, config, prime):
    def unary(name):
        try:
            channel.unary_unary(f"/{SERVICE}/{name}")(UNARY, timeout=12)
            raise AssertionError("expected failure")
        except grpc.RpcError as exc:
            assert (exc.code(), exc.details()) == (grpc.StatusCode.UNAVAILABLE, "scripted"), exc

    options = (("grpc.enable_retries", 1), ("grpc.service_config", config))
    with grpc.insecure_channel(address, options=options) as channel:
        grpc.channel_ready_future(channel).result(timeout=5)
        for _ in range(prime):
            unary("Prime")
        path = f"/{SERVICE}/{shape}"
        upload = shape == "Upload"
        if upload:
            call = channel.stream_unary(path).future(iter(PARTS), timeout=12)
        else:
            call = channel.stream_stream(path)(iter(PARTS), timeout=12)
            if not mode.startswith("trailers-"):
                assert next(call) == REPLY
        if mode in ("held", "cancel"):
            with socket.create_connection(sync, timeout=6) as conn:
                assert conn.recv(1) == b"R"
            if mode == "held":
                unary("Probe")
            assert call.cancel()
        else:
            try:
                if upload:
                    assert call.result() == REPLY
                else:
                    assert list(call) == []
                assert mode.endswith("ok")
            except grpc.RpcError as exc:
                expected = grpc.StatusCode.UNAVAILABLE if mode.endswith("qualifying") else grpc.StatusCode.INVALID_ARGUMENT
                assert (exc.code(), exc.details()) == (expected, "stream-terminal"), exc
        if mode != "held":
            unary("Probe")


def capture(client, shape, mode):
    held = mode in ("held", "cancel")
    prime = 3 if mode == "trailers-once-ok" else int(mode.endswith("ok") or mode == "held")
    policy_methods = ["Prime", "Probe"]
    if not mode.startswith(("plain-", "hedge-")):
        policy_methods.append(shape)
    policies = [{"name": [{"service": SERVICE, "method": m} for m in policy_methods],
                 "retryPolicy": {"maxAttempts": 2, "initialBackoff": "0.025s",
                                 "maxBackoff": "0.025s", "backoffMultiplier": 1,
                                 "retryableStatusCodes": ["UNAVAILABLE", "CANCELLED"]}}]
    if mode.startswith("hedge-"):
        policies.append({"name": [{"service": SERVICE, "method": shape}], "hedgingPolicy": {
            "maxAttempts": 2, "hedgingDelay": "60s", "nonFatalStatusCodes": ["UNAVAILABLE"]}})
    config = json.dumps({
        "retryThrottling": {"maxTokens": 6 if mode == "trailers-once-ok" else 4, "tokenRatio": 1.0},
        "methodConfig": policies,
    })
    entries = {"Prime": [], shape: [], "Probe": []}
    ready = threading.Event()
    cancelled = threading.Event()
    gate_done = threading.Event()

    def record(method, context):
        entries[method].append(dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts"))

    def unary(name, request, context):
        assert request == UNARY
        record(name, context)
        if name == "Prime":
            context.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        if name == "Probe" and mode == "cancel":
            assert cancelled.wait(8), "local cancellation did not reach the server"
        context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")

    def begin(requests, context):
        record(shape, context)
        assert list(requests) == PARTS
        if not mode.startswith("trailers-"):
            context.send_initial_metadata((("x-stage", "open"),))
        if held:
            assert context.add_callback(cancelled.set)

    def end(context):
        if held:
            ready.set()
            assert cancelled.wait(15), "no remote cancellation"
            return
        if mode.endswith("ok"):
            return
        if mode.endswith("refusal"):
            context.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
        code = grpc.StatusCode.UNAVAILABLE if mode.endswith("qualifying") else grpc.StatusCode.INVALID_ARGUMENT
        context.abort(code, "stream-terminal")

    def upload(requests, context):
        begin(requests, context)
        end(context)
        return REPLY

    def bidi(requests, context):
        begin(requests, context)
        if not mode.startswith("trailers-"):
            yield REPLY
        end(context)

    def gate(listener):
        connection, _ = listener.accept()
        with connection:
            assert ready.wait(8), "server did not open streaming method"
            connection.sendall(b"R")
        gate_done.set()

    with socket.socket() as listener, ThreadPoolExecutor(max_workers=5) as pool:
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.settimeout(16)
        sync = listener.getsockname()
        if held:
            gate_future = pool.submit(gate, listener)
        server = grpc.server(pool)
        handlers = {
            "Prime": grpc.unary_unary_rpc_method_handler(lambda r, c: unary("Prime", r, c)),
            "Probe": grpc.unary_unary_rpc_method_handler(lambda r, c: unary("Probe", r, c)),
            "Upload": grpc.stream_unary_rpc_method_handler(upload),
            "Bidi": grpc.stream_stream_rpc_method_handler(bidi),
        }
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(SERVICE, handlers),))
        port = server.add_insecure_port("127.0.0.1:0")
        addr = f"127.0.0.1:{port}"
        server.start()
        try:
            if client == "grpcio":
                grpcio_client(addr, sync, shape, mode, config, prime)
            else:
                if client == "java":
                    cp = os.environ.get("INPUT_PEER_CP", "classes:jars/*")
                    cmd = ["java", "-XX:ActiveProcessorCount=2", "-cp", cp, "InputPeer"]
                else:
                    cmd = [client]
                subprocess.run([*cmd, addr, f"{sync[0]}:{sync[1]}", shape, mode,
                                config, str(int(prime))], check=True, timeout=24)
            if held:
                gate_future.result(timeout=1)
                assert gate_done.is_set() and cancelled.wait(5)
        finally:
            server.stop(0).wait()
    assert entries["Prime"] == [None] * prime
    stream_entries = ([None], [None, "1"]) if mode == "trailers-qualifying" and client in ("grpcio", "java") else ([None],)
    assert entries[shape] in stream_entries and entries["Probe"] in ([None], [None, "1"]), entries
    print(json.dumps({"shape": shape, "mode": mode, "previous_rpc_attempts": entries,
                      "peer_observed_cancel": cancelled.is_set()}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", help="native binary, java or grpcio")
    parser.add_argument("--case", nargs=2, metavar=("SHAPE", "MODE"))
    args = parser.parse_args()
    if args.case:
        capture(args.client, *args.case)
    else:
        for shape in ("Upload", "Bidi"):
            for mode in MODES:
                if shape == "Upload" and mode in ("trailers-ok", "trailers-once-ok"):
                    continue  # A successful upload has a mandatory unary response.
                subprocess.run([sys.executable, __file__, args.client, "--case", shape, mode], check=True)
