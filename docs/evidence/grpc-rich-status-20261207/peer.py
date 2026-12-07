"""Check the public Greeter client and grpcio against the same live failure fixture."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
import subprocess

import grpc
from google.protobuf.any_pb2 import Any
from google.protobuf.message import DecodeError
from google.rpc.status_pb2 import Status
from grpc_status import rpc_status

KEY = "grpc-status-details-bin"
OUTER_MESSAGE = "outer"
OUTER_CODE = grpc.StatusCode.PERMISSION_DENIED
DETAIL = Any(type_url="type.googleapis.com/example.Detail", value=b"\x08\x01")


def serialize(code, message):
    return Status(code=code, message=message, details=[DETAIL]).SerializeToString()


DETAILS = {
    "matching": serialize(7, OUTER_MESSAGE),
    "conflicting_code": serialize(14, OUTER_MESSAGE),
    "no_trailer": None,
    "malformed": b"\x0a",
    "different_message": serialize(7, "inner"),
    "omitted_code": serialize(0, OUTER_MESSAGE),
    "explicit_zero": b"\x08\x00" + serialize(0, OUTER_MESSAGE),
    "empty_present": b"",
}


def check_python(target, initial_headers):
    rows = []
    with grpc.insecure_channel(target) as channel:
        call = channel.unary_unary("/helloworld.Greeter/SayHello")
        for case, expected in DETAILS.items():
            try:
                call(b"", metadata=(("x-fixture", case),), timeout=5)
            except grpc.RpcError as error:
                assert (("x-phase", "open") in error.initial_metadata()) == initial_headers
                raw = [v for k, v in error.trailing_metadata() if k == KEY]
                assert raw == ([] if expected is None else [expected])
                assert (error.code(), error.details()) == (OUTER_CODE, OUTER_MESSAGE)
                try:
                    status = rpc_status.from_call(error)
                    typed = "absent" if status is None else f"ok,{status.code},{status.message},{len(status.details)}"
                except (ValueError, DecodeError) as e:
                    typed = type(e).__name__
                want = {"matching": "ok,7,outer,1", "no_trailer": "absent", "malformed": "DecodeError"}
                assert typed == want.get(case, "ValueError"), (case, typed)
                rows.append({"case": case, "client": "grpcio", "outer_code": 7,
                             "outer_message": error.details(), "trailer": [v.hex() for v in raw], "typed": typed})
            else:
                raise AssertionError(f"{case} completed successfully")
    return rows


def check_native(executable, target, baseline):
    result = subprocess.run([executable, target, *DETAILS], check=True, capture_output=True, text=True, timeout=15)
    rows = []
    expected_typed = {"matching": "ok,7,outer,1", "no_trailer": "ok,7,outer,0",
                      "different_message": "ok,7,inner,1"}
    if baseline:
        expected_typed.update({"conflicting_code": "ok,14,outer,1", "omitted_code": "ok,0,outer,1",
                               "explicit_zero": "ok,0,outer,1", "empty_present": "ok,7,outer,0"})
    lines = result.stdout.splitlines()
    assert len(lines) == len(DETAILS)
    for (case, supplied), line in zip(DETAILS.items(), lines):
        name, code, message, raw, typed = line.split("\t")
        assert (name, code, message, raw) == (case, "7", OUTER_MESSAGE, (supplied or b"").hex())
        assert typed == expected_typed.get(case, "error,13"), (case, typed)
        rows.append({"case": case, "client": "pbrs-grpc", "outer_code": 7,
                     "outer_message": message, "details": raw, "typed": typed})
    return rows


def run(executable, baseline, initial_headers):
    assert not Status.DESCRIPTOR.fields_by_name["code"].has_presence
    assert Status.FromString(DETAILS["omitted_code"]) == Status.FromString(DETAILS["explicit_zero"])
    seen = Counter()

    def serve(data, context):
        assert data == b""  # Empty HelloRequest.
        case = dict(context.invocation_metadata())["x-fixture"]
        seen[case] += 1
        if initial_headers:
            context.send_initial_metadata((("x-phase", "open"),))
        raw = DETAILS[case]
        if raw is not None:
            context.set_trailing_metadata([(KEY, raw)])
        context.abort(OUTER_CODE, OUTER_MESSAGE)

    with ThreadPoolExecutor(max_workers=1) as pool:
        server = grpc.server(pool)
        service = grpc.method_handlers_generic_handler(
            "helloworld.Greeter", {"SayHello": grpc.unary_unary_rpc_method_handler(serve)})
        server.add_generic_rpc_handlers([service])
        port = server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            target = f"127.0.0.1:{port}"
            rows = check_python(target, initial_headers) + check_native(executable, target, baseline)
            assert seen == {case: 2 for case in DETAILS}
            for row in rows:
                print(json.dumps(row, separators=(",", ":")))
        finally:
            server.stop(0).wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native", help="path to the compiled native client")
    parser.add_argument("--baseline", action="store_true", help="assert earlier native behavior")
    parser.add_argument("--initial-headers", action="store_true", help="send initial response metadata before terminating")
    args = parser.parse_args()
    run(args.native, args.baseline, args.initial_headers)
