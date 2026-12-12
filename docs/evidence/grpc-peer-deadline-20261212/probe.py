"""Observe a prompt trailers-only DEADLINE_EXCEEDED from an official grpcio server."""
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess
import sys
import threading

import grpc

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "grpc-a6-timeout-only-20261207"))
from oracle import REPLY, REQUEST, SERVICE, config, invoke


def observe(client, listed):
    document = json.loads(config("empty"))
    policy = document["methodConfig"][0]["retryPolicy"]
    policy["perAttemptRecvTimeout"] = "1s"
    if listed:
        policy["retryableStatusCodes"] = ["DEADLINE_EXCEEDED"]
    previous = []
    payloads = []
    lock = threading.Lock()

    def reject_once(request, context):
        with lock:
            first = not previous
            previous.append(dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts"))
            payloads.append(request)
        if first:
            # Use the same message as the native local deadline.
            context.abort(grpc.StatusCode.DEADLINE_EXCEEDED, "deadline exceeded")
        return REPLY

    with ThreadPoolExecutor(max_workers=2) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler(
            SERVICE, {"Probe": grpc.unary_unary_rpc_method_handler(reject_once)}
        )])
        port = server.add_insecure_port("127.0.0.1:0")
        assert port
        server.start()
        try:
            address = f"127.0.0.1:{port}"
            if client == "grpcio-enabled":
                status = invoke(client, address, json.dumps(document))
            else:
                # The older oracle only accepts OK and UNAVAILABLE from a native client.
                status = subprocess.check_output(
                    [client, address, json.dumps(document), "Probe"], text=True, timeout=8
                ).strip()
        finally:
            server.stop(0).wait()
    assert previous in ([None], [None, "1"]), previous
    assert payloads == [REQUEST] * len(previous)
    assert status == ("OK" if len(previous) == 2 else "DEADLINE_EXCEEDED"), status
    return dict(listed=listed, status=status, previous=previous)


if __name__ == "__main__":
    assert grpc.__version__ == "1.84.0"
    for enabled in (False, True):
        print(json.dumps(observe(sys.argv[1], enabled)))
