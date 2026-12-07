"""Check a public unary retry at the half-capacity boundary after decimal credits."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import importlib.util
import json
from pathlib import Path
import subprocess
import sys

import grpc

# Share the same native driver, Java Netty client, and Python client as the hedge probe.
def load_peer(path):
    spec = importlib.util.spec_from_file_location("hedge_peer", path)
    peer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(peer)
    return peer


def capture(client, ratio, credits, peer):
    counts = [[] for _ in range(credits + 3)]
    config = {
        "retryThrottling": {"maxTokens": 4, "tokenRatio": ratio},
        "methodConfig": [{
            "name": [{"service": peer.SERVICE, "method": "Probe"}],
            "retryPolicy": {"maxAttempts": 2, "initialBackoff": "0.025s",
                            "maxBackoff": "0.025s", "backoffMultiplier": 1,
                            "retryableStatusCodes": ["UNAVAILABLE"]},
        }],
    }

    def handler(request, context):
        assert len(request) == 3 and request[:2] == b"\x0a\x01"
        call = request[-1] - ord("a")
        assert 0 <= call < len(counts)
        counts[call].append(dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts"))
        if call < 2:
            context.set_trailing_metadata((("grpc-retry-pushback-ms", "-1"),))
            context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")
        if call == len(counts) - 1:
            context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")
        return peer.REPLY

    with ThreadPoolExecutor(max_workers=2) as pool:
        server = grpc.server(pool)
        methods = {"Probe": grpc.unary_unary_rpc_method_handler(handler)}
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(peer.SERVICE, methods),))
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            result = peer.invoke(client, f"127.0.0.1:{port}", json.dumps(config), ["Probe"] * len(counts))
        finally:
            server.stop(0).wait()
    assert result == ["UNAVAILABLE"] * 2 + ["OK"] * credits + ["UNAVAILABLE"]
    assert all(arrivals == [None] for arrivals in counts[:-1]), counts
    assert counts[-1] in ([None], [None, "1"]), counts[-1]
    print(json.dumps({"ratio": ratio, "single_attempt_successes": credits,
                      "probe_previous_attempts": counts[-1]}), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", help="absolute native binary path, java or grpcio")
    parser.add_argument("--peer", type=Path, default=Path(__file__).resolve().parent.parent /
                        "grpc-a6-hedge-throttle-20261207" / "oracle.py")
    cases = [(0.1, 9), (0.1, 10), (0.1, 11), (0.125, 8), (0.5, 2), (0.5004, 2), (0.501, 2)]
    parser.add_argument("--case", type=int, choices=range(len(cases)))
    args = parser.parse_args()
    assert grpc.__version__ == "1.84.0"
    if args.case is None:
        # C-core can share throttle state across channels within a process.
        for case in range(len(cases)):
            subprocess.run([sys.executable, __file__, args.client, "--peer", str(args.peer),
                            "--case", str(case)], check=True)
    else:
        capture(args.client, *cases[args.case], load_peer(args.peer))
