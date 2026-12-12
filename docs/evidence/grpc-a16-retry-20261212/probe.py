"""Serve each Greeter shape with a direct success and a retry before success."""

from concurrent.futures import ThreadPoolExecutor
import subprocess
import sys

import grpc

METHODS = (
    ("SayHello", grpc.unary_unary_rpc_method_handler),
    ("ServerHello", grpc.unary_stream_rpc_method_handler),
    ("ClientHello", grpc.stream_unary_rpc_method_handler),
    ("StreamHello", grpc.stream_stream_rpc_method_handler),
)


def check(client, shape, method, handler, retry):
    seen = []

    def serve(request, context):
        seen.append([request] if shape < 2 else list(request))
        if retry and len(seen) == 1:
            context.abort(grpc.StatusCode.UNAVAILABLE, "first")
        reply = b"\x0a\x02ok"
        return iter([reply]) if shape in (1, 3) else reply

    with ThreadPoolExecutor(max_workers=1) as pool:
        server = grpc.server(pool)
        greeter = grpc.method_handlers_generic_handler(
            "helloworld.Greeter", {method: handler(serve)}
        )
        server.add_generic_rpc_handlers((greeter,))
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            subprocess.run(
                [client, str(port), str(shape), str(retry)], check=True, timeout=10
            )
        finally:
            server.stop(0).wait()
    expected = [[b"\x0a\x05hello"]] * (retry + 1)
    if seen != expected:
        raise AssertionError((method, retry, seen))


if __name__ == "__main__":
    if grpc.__version__ != "1.84.0":
        raise RuntimeError("Use grpcio==1.84.0 for this comparison")
    for index, (name, factory) in enumerate(METHODS):
        for retry in (0, 1):
            check(sys.argv[1], index, name, factory, retry)
