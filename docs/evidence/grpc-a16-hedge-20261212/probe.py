"""Compare the hedged client's binary log with two grpcio servers."""
from concurrent.futures import ThreadPoolExecutor
import subprocess
import sys
from threading import Event, Lock

import grpc


def run(client, case):
    first_started = Event()
    first_ended = Event()
    both_active = Event()
    lock = Lock()
    seen = []

    def handler(index):
        def respond(request, context):
            with lock:
                seen.append((index, request))
            if index == 1:
                first_started.set()
                if case == "blocked":
                    context.add_callback(first_ended.set)
                    if not first_ended.wait(timeout=4):
                        context.abort(grpc.StatusCode.INTERNAL, "first RPC still active")
                    return b"\x0a\x07ignored"
                if case == "rejected":
                    context.abort(grpc.StatusCode.UNAVAILABLE, "discarded")
            elif first_started.is_set() and not first_ended.is_set():
                both_active.set()
            return b"\x0a\x02ok"

        return grpc.unary_unary_rpc_method_handler(respond)

    with ThreadPoolExecutor(max_workers=4) as pool:
        servers = []
        ports = []
        try:
            for index in (1, 2):
                server = grpc.server(pool)
                service = grpc.method_handlers_generic_handler(
                    "helloworld.Greeter", {"SayHello": handler(index)}
                )
                server.add_generic_rpc_handlers((service,))
                port = server.add_insecure_port("127.0.0.1:0")
                ports.append(str(port))
                server.start()
                servers.append(server)
            result = subprocess.check_output([client, *ports], timeout=10, text=True)
            expected = [1] if case == "immediate" else [1, 2]
            assert seen == [(i, b"\x0a\x05hello") for i in expected], seen
            if case == "blocked":
                assert both_active.is_set() and first_ended.wait(timeout=1)
            print(case, result.strip())
        finally:
            for server in servers:
                server.stop(0).wait()


if __name__ == "__main__":
    assert grpc.__version__ == "1.84.0"
    for scenario in ("immediate", "blocked", "rejected"):
        run(sys.argv[1], scenario)
