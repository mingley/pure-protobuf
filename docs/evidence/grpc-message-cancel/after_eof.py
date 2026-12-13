"""Check both Rust clients against the same loopback grpcio server."""
from concurrent.futures import ThreadPoolExecutor
import subprocess
import sys

import grpc


def check(executable):
    if grpc.__version__ != "1.84.0":
        raise SystemExit("Use grpcio 1.84.0 for this comparison")
    seen = []

    def reply(request, context):
        if not isinstance(request, bytes):
            request, = request
        seen.append(request)
        remaining = context.time_remaining()
        if remaining is None or not 0 < remaining < 2:
            context.abort(grpc.StatusCode.INVALID_ARGUMENT, "expected a short deadline")
        context.set_trailing_metadata((("x-terminal", "kept"), ("x-terminal-bin", b"\x00\x01\xff")))
        yield b"\x0a\x05reply"

    methods = {
        "ServerHello": grpc.unary_stream_rpc_method_handler(reply),
        "StreamHello": grpc.stream_stream_rpc_method_handler(reply),
    }
    failed = []
    with ThreadPoolExecutor(max_workers=2) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler("helloworld.Greeter", methods),))
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            for client in ("tonic", "native"):
                for method in methods:
                    seen.clear()
                    result = subprocess.run([executable, str(port), client, method], timeout=8)
                    ok = result.returncode == 0 and seen == [b"\x0a\x07request"]
                    print(client, method, "PASS" if ok else "FAIL", flush=True)
                    if not ok:
                        failed.append((client, method))
        finally:
            server.stop(0).wait()
    if failed:
        raise SystemExit(f"failed cases {failed}")


if __name__ == "__main__":
    check(sys.argv[1])
