"""Compare the official propagator, the public native API, and the public native server."""
import argparse
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess


PARENT = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"


def many(n):
    return ",".join(f"v{i}=x" for i in range(n))


CASES = {
    "unique": ["a=1,b=2,c=3"],
    "same": ["a=1,a=1"],
    "different": ["a=1,b=2,a=3"],
    "cross": ["a=1,b=2", "c=3,a=4"],
    "full_key": ["ten@vendor=1,tenant@vendor=2,ten@vendor1=3"],
    "at_32_unique": [many(31), "v31=x"],
    "at_32_duplicate": [many(31), "v0=repeat"],
    "at_33_unique": [many(32), "v32=x"],
    "at_33_duplicate": [many(32), "v0=repeat"],
}


def official():
    from importlib.metadata import version
    from opentelemetry import trace
    from opentelemetry.trace.propagation.tracecontext import TraceContextTextMapPropagator
    assert version("opentelemetry-api") == "1.46.1"
    p = TraceContextTextMapPropagator()
    for name, fields in CASES.items():
        cx = p.extract({"traceparent": PARENT, "tracestate": fields})
        remote = trace.get_current_span(cx).get_span_context()
        out = {}
        p.inject(out, context=cx)
        assert remote.is_remote and out["traceparent"] == PARENT
        expected = ",".join(fields) if name in {"unique", "full_key", "at_32_unique"} else None
        assert out.get("tracestate") == expected
        yield {"case": name, "state": expected, "valid_parent": True}


def expected_native(name, fields, baseline, direct=False):
    pairs = ",".join(fields).split(",")
    selected = pairs if direct else pairs[:32]
    repeat = len({pair.split("=", 1)[0] for pair in selected}) != len(selected)
    if not baseline and (repeat or len(selected) > 32):
        return ""
    return ",".join(selected)


def native(probe, baseline):
    for mode in ("extract", "direct"):
        env = os.environ.copy()
        cases = CASES
        if mode == "direct":
            env["DIRECT"] = "1"
            cases = {**CASES, "digit_initial": ["7vendor=value"]}
        else:
            env.pop("DIRECT", None)
        for name, fields in cases.items():
            state, emitted = subprocess.check_output([probe, *fields], text=True, env=env).splitlines()
            expected = expected_native(name, fields, baseline, direct=mode == "direct")
            assert emitted == (expected or "<absent>"), (name, mode, emitted, expected)
            if mode == "extract":
                assert state == expected
            else:
                assert state == ",".join(fields) # Application-owned input is immutable.
            yield {"case": name, "mode": mode, "state": state, "emit": emitted}


def tcp(server, baseline, fixture):
    # Reuse the public generated Greeter and ServerTracing fixture.
    spec = importlib.util.spec_from_file_location("w3c_cross", fixture)
    peer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(peer)
    assert peer.grpc.__version__ == "1.84.0"
    peer.CASES = [(name, fields, expected_native(name, fields, True), expected_native(name, fields, False))
                  for name, fields in CASES.items()]
    output = io.StringIO()
    with contextlib.redirect_stdout(output):
        peer.run(server, baseline)
    return [json.loads(line) for line in output.getvalue().splitlines()]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server")
    parser.add_argument("probe")
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--fixture", type=Path, default=Path(__file__).resolve().parent.parent / "grpcio-native" / "peer.py")
    args = parser.parse_args()
    print(json.dumps({"official": list(official()), "native": list(native(args.probe, args.baseline)),
                      "tcp": tcp(args.server, args.baseline, args.fixture)}, separators=(",", ":")))
