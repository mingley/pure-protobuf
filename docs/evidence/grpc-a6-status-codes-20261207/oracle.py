"""Compare service-config status code forms through public retry and hedging channels."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
import subprocess
import sys

import grpc

CASES = {"integer": 14, "canonical": "UNAVAILABLE", "lower": "unavailable",
         "mixed": "UnAvAiLaBlE", "numeric-string": "14", "out-of-range": 17,
         "unknown": "NOT_A_CODE", "fractional": 14.5}
SERVICE = "oracle.Hedge"
REPLY = b"\x0a\x02ok"
REQUEST = b"\x0a\x01a"


def capture(client, policy, form):
    member = CASES[form]
    if policy == "retry":
        method, key = "Probe", "retryPolicy"
        options = {"maxAttempts": 2, "initialBackoff": "0.025s", "maxBackoff": "0.025s",
                   "backoffMultiplier": 1, "retryableStatusCodes": [member]}
    else:
        method, key = "Hedge", "hedgingPolicy"
        options = {"maxAttempts": 2, "hedgingDelay": "0.100s", "nonFatalStatusCodes": [member]}
    config = json.dumps({"methodConfig": [{"name": [{"service": SERVICE, "method": method}], key: options}]})
    attempts = []

    def handler(request, context):
        assert request == REQUEST
        previous = dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts")
        attempts.append(previous)
        if previous is None:
            context.abort(grpc.StatusCode.UNAVAILABLE, "scripted")
        assert previous == "1"
        return REPLY

    with ThreadPoolExecutor(max_workers=3) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers((grpc.method_handlers_generic_handler(
            SERVICE, {method: grpc.unary_unary_rpc_method_handler(handler)}),))
        addr = f"127.0.0.1:{server.add_insecure_port('127.0.0.1:0')}"
        server.start()
        try:
            detail = None
            if client == "grpcio":
                with grpc.insecure_channel(addr, options=(("grpc.enable_retries",1),("grpc.service_config",config))) as channel:
                    try:
                        value = channel.unary_unary(f"/{SERVICE}/{method}")(REQUEST, timeout=7)
                        assert value == REPLY
                        result = "OK"
                    except grpc.RpcError as exc:
                        result = exc.code().name
                        detail = exc.details().replace(addr, "loopback")
            else:
                cmd = ([client] if client != "java" else [
                    "java", "-XX:ActiveProcessorCount=1", "-cp", os.environ["HEDGE_PEER_CP"], "HedgePeer"])
                proc = subprocess.run([*cmd, addr, config, method], capture_output=True, text=True, timeout=10)
                if proc.returncode == 0:
                    result = proc.stdout.strip()
                    if result.startswith("CONFIG_REJECTED "):
                        detail = result.removeprefix("CONFIG_REJECTED ")
                        result = "INVALID_ARGUMENT"
                    assert result in ("OK", "UNAVAILABLE", "INVALID_ARGUMENT")
                else:
                    result = "CLIENT_REJECTED" if not attempts else "CLIENT_ERROR"
                    # Distinguish constructor/channel config errors from unexpected runtime failures.
                    lines = [line.strip() for line in proc.stderr.splitlines()
                             if "Exception" in line or "error" in line.lower() or "assertion" in line.lower()]
                    detail = " | ".join(lines[:3])[:350]
        finally:
            server.stop(0).wait()
    assert attempts in ([], [None], [None, "1"]), attempts
    print(json.dumps({"policy": policy, "form": form, "value": member, "result": result,
                      "previous": attempts, "detail": detail}, ensure_ascii=True), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client")
    parser.add_argument("--case", nargs=2)
    args = parser.parse_args()
    assert grpc.__version__ == "1.84.0"
    if args.case:
        capture(args.client, *args.case)
    else:
        for policy in ("retry", "hedge"):
            for form in CASES:
                subprocess.run([sys.executable, __file__, args.client, "--case", policy, form], check=True)
