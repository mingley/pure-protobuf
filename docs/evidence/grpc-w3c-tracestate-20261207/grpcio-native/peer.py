"""Send ordered metadata using grpcio; inspect the native server's typed Greeter reply."""
import argparse
import json
import subprocess

import grpc
import hello_pb2

TRACE_ID = "4bf92f3577b34da6a3ce929d0e0e4736"
SPAN_ID = "00f067aa0ba902b7"
PARENT = f"00-{TRACE_ID}-{SPAN_ID}-01"
PUNCT = "9a-_*/@sys-name=ok"
TILDE = "mid=left~right~"
FALLBACK = "t@" + "v" * 14 + "=ok"
# Expected state per source, before and after the fix. Both return the same raw fields.
CASES = [
    ("absent", [], "", ""),
    ("single_ascii", ["first=1,mid=2,last=3"], "first=1,mid=2,last=3", "first=1,mid=2,last=3"),
    ("split_ascii", ["first=1", "mid=2,last=3"], "first=1", "first=1,mid=2,last=3"),
    ("split_reverse", ["last=3", "mid=2", "first=1"], "last=3", "last=3,mid=2,first=1"),
    ("tenant_punctuation", [PUNCT], "", PUNCT),
    ("tilde", [TILDE], "", TILDE),
    ("combined", ["first=1", PUNCT, TILDE], "first=1", f"first=1,{PUNCT},{TILDE}"),
    ("empty_between", ["", "first=1", "", "last=3"], "", "first=1,last=3"),
    # Rust OpenTelemetry 0.31.0 cannot represent the 14-byte system. Preserve its neighbors.
    ("sdk_boundary", [f"first=1,{FALLBACK},last=3"], "", "first=1,last=3"),
]


def run(executable, baseline):
    with subprocess.Popen([executable], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as server:
        try:
            endpoint = server.stdout.readline().strip()
            with grpc.insecure_channel(endpoint) as channel:
                call = channel.unary_unary("/helloworld.Greeter/SayHello",
                    request_serializer=hello_pb2.HelloRequest.SerializeToString,
                    response_deserializer=hello_pb2.HelloReply.FromString)
                for name, fields, before, after in CASES:
                    metadata = [("traceparent", PARENT), *(("tracestate", f) for f in fields)]
                    reply = call(hello_pb2.HelloRequest(name=name), metadata=metadata, timeout=5)
                    values = reply.message.split("\n")
                    assert values[:3] == [name, TRACE_ID, SPAN_ID]
                    assert values[4:] == [str(len(fields)), *fields]
                    assert values[3] == (before if baseline else after), (name, values)
                    print(json.dumps({"case": name, "received": fields, "parent_state": values[3]},
                                     separators=(",", ":")))
            server.communicate(input="stop\n", timeout=5)
            assert server.returncode == 0
        finally:
            if server.poll() is None:
                server.kill()
                server.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable")
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    assert grpc.__version__ == "1.84.0"
    run(args.executable, args.baseline)
