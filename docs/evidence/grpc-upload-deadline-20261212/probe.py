"""Observe the native lifecycle and binary log against a local grpcio server."""
from concurrent.futures import ThreadPoolExecutor
import json
import subprocess
import sys

import grpc


def probe(client, method, headers):
    calls = []

    def reject(requests, context):
        calls.append(list(requests))
        if headers:
            context.send_initial_metadata((("x-test", "committed"),))
        context.abort(grpc.StatusCode.DEADLINE_EXCEEDED, "deadline exceeded")

    handler = (grpc.stream_unary_rpc_method_handler if method == "ClientHello"
               else grpc.stream_stream_rpc_method_handler)
    with ThreadPoolExecutor(max_workers=1) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(
            "helloworld.Greeter", {method: handler(reject)}
        ),))
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            result = subprocess.check_output([client, str(port), method], text=True, timeout=10)
        finally:
            server.stop(0).wait()

    cancellations, at = result.split()
    if calls != [[b"\x0a\x05hello"]] or at != ("stream" if headers and method == "StreamHello" else "call"):
        raise ValueError((calls, at))
    return dict(grpcio=grpc.__version__, method=method, initial_headers=headers,
                requests=len(calls), status_at=at, cancellations=int(cancellations))


if __name__ == "__main__":
    if grpc.__version__ != "1.84.0":
        raise SystemExit("Use grpcio 1.84.0 for this comparison")
    for method in ("ClientHello", "StreamHello"):
        for headers in (False, True):
            print(json.dumps(probe(sys.argv[1], method, headers)))
