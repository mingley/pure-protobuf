"""Check both Rust clients against the same loopback grpcio server."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from itertools import groupby
from statistics import median
import subprocess
import sys
import time

import grpc


def check_python(port, method):
    with grpc.insecure_channel(f"127.0.0.1:{port}") as channel:
        grpc.channel_ready_future(channel).result(timeout=3)
        path = f"/helloworld.Greeter/{method}"
        request = b"\x0a\x07request"
        start = time.monotonic()
        if method == "ServerHello":
            stream = channel.unary_stream(path)(request, timeout=1)
        else:
            stream = channel.stream_stream(path)(iter([request]), timeout=1)
        if stream.initial_metadata() or time.monotonic() - start >= 1:
            raise ValueError("expected trailers-only response before expiry")
        time.sleep(1.05)
        if next(stream, None) is not None or stream.code() != grpc.StatusCode.OK:
            raise ValueError("expected clean end")
        if dict(stream.trailing_metadata()) != {"x-terminal": "kept", "x-terminal-bin": b"\x00\x01\xff"}:
            raise ValueError("trailing metadata mismatch")


def measure(executable, port):
    result = subprocess.run([executable, str(port)], check=True, timeout=24, stdout=subprocess.PIPE, text=True)
    rows = (line.split(",") for line in result.stdout.splitlines())
    cases = set()
    for case, group in groupby(rows, lambda row: tuple(row[:3])):
        samples = list(group)
        if [int(row[3]) for row in samples] != list(range(128)):
            raise ValueError("incomplete allocation sample")
        requests = median(int(row[4]) for row in samples)
        size = median(int(row[5]) for row in samples)
        print(f"bidi={case[0]} body={case[1]} timed={case[2]} requests={requests} bytes={size}", file=sys.stderr)
        cases.add(case)
    if len(cases) != 8:
        raise ValueError("missing allocation control")
    sys.stdout.write(result.stdout)


def check(executable, empty, allocations):
    if grpc.__version__ != "1.84.0":
        raise SystemExit("Use grpcio 1.84.0 for this comparison")
    seen = []

    def reply(request, context):
        if not isinstance(request, bytes):
            request, = request
        seen.append(request)
        remaining = context.time_remaining()
        if allocations:
            if request not in (b"\x0a\x04none", b"\x0a\x04body"):
                context.abort(grpc.StatusCode.INVALID_ARGUMENT, "invalid allocation probe")
            send_reply = request.endswith(b"body")
        else:
            if remaining is None or not 0 < remaining < 2:
                context.abort(grpc.StatusCode.INVALID_ARGUMENT, "expected a short deadline")
            send_reply = not empty
        context.set_trailing_metadata((("x-terminal", "kept"), ("x-terminal-bin", b"\x00\x01\xff")))
        if send_reply:
            yield b"\x0a\x05reply"

    methods = {
        "ServerHello": grpc.unary_stream_rpc_method_handler(reply),
        "StreamHello": grpc.stream_stream_rpc_method_handler(reply),
    }
    failed = []
    with ThreadPoolExecutor(max_workers=1 if allocations else 2) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler("helloworld.Greeter", methods),))
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            if allocations:
                measure(executable, port)
                if len(seen) != 8 * (32 + 128):
                    raise ValueError("unexpected number of measured or warmup calls")
                return
            clients = ("tonic", "native", "grpcio") if empty else ("tonic", "native")
            for client in clients:
                for method in methods:
                    seen.clear()
                    if client == "grpcio":
                        check_python(port, method)
                        ok = True
                    else:
                        args = [executable, str(port), client, method]
                        if empty:
                            args.append("--empty")
                        ok = subprocess.run(args, timeout=8).returncode == 0
                    ok = ok and seen == [b"\x0a\x07request"]
                    print(client, method, "PASS" if ok else "FAIL", flush=True)
                    if not ok:
                        failed.append((client, method))
        finally:
            server.stop(0).wait()
    if failed:
        raise SystemExit(f"failed cases {failed}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--allocations", action="store_true", help="run the read_allocations example")
    mode.add_argument("--empty", action="store_true", help="send trailers-only OK and delay the first read")
    options = parser.parse_args()
    check(options.executable, options.empty, options.allocations)
