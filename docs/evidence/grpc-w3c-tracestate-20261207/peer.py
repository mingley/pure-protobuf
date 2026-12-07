"""Exercise OpenTelemetry's public W3C propagator on metadata received by grpcio."""
from concurrent.futures import ThreadPoolExecutor
from importlib.metadata import version
import json

import grpc
from opentelemetry import trace
from opentelemetry.propagators.textmap import Getter
from opentelemetry.trace.propagation.tracecontext import TraceContextTextMapPropagator

PARENT = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"
PROPAGATOR = TraceContextTextMapPropagator()

class MetadataGetter(Getter):
    def get(self, carrier, key):
        return [value for name, value in carrier if name == key] or None

    def keys(self, carrier):
        return [key for key, _ in carrier]

def read(request, context):
    carrier = context.invocation_metadata()
    received = [value for key, value in carrier if key == "tracestate"]
    extracted = PROPAGATOR.extract(carrier, getter=MetadataGetter())
    remote = trace.get_current_span(extracted).get_span_context()
    forwarded = {}
    PROPAGATOR.inject(forwarded, context=extracted)
    assert remote.is_valid and remote.is_remote and forwarded["traceparent"] == PARENT
    return json.dumps([received, list(remote.trace_state.items()), forwarded.get("tracestate")]).encode()

combined = "first=one,9a-_*/@sys-name=left~right~,last=~"
boundary = "a" * 241 + "@" + "v" * 14 + "=" + "~" * 256
cases = [
    ("single", [combined], combined),
    ("split", ["first=one", "9a-_*/@sys-name=left~right~,last=~"], combined),
    ("reordered", ["last=~","9a-_*/@sys-name=left~right~","first=one"], "last=~,9a-_*/@sys-name=left~right~,first=one"),
    ("empty_fields", ["","first=one","","last=~"], "first=one,last=~"),
    ("max_tenant_vendor_value", [boundary], boundary),
    ("digit_initial_simple_key", ["9a-b/c*=~","x=1"], None), # simple digit-initial key
    ("extra_long_tenant", ["a" * 242 + "@v=x"], None),
    ("extra_long_vendor", ["t@" + "v" * 15 + "=x"], None),
    ("digit_initial_vendor", ["t@7v=x"], None),
    ("duplicate", ["first=one","first=two"], None),
]
if __name__ == "__main__":
    assert version("opentelemetry-api") == "1.46.1" and grpc.__version__ == "1.84.0"
    with ThreadPoolExecutor(max_workers=1) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler("trace.Peer", {"Read": grpc.unary_unary_rpc_method_handler(read)})])
        port=server.add_insecure_port("127.0.0.1:0")
        server.start()
        try:
            with grpc.insecure_channel(f"127.0.0.1:{port}") as client:
                call = client.unary_unary("/trace.Peer/Read")
                for name, fields, expected in cases:
                    sent = [("traceparent", PARENT), *(("tracestate", field) for field in fields)]
                    received, members, forwarded = json.loads(call(b"",metadata=sent,timeout=5))
                    assert received == fields, (name, received)
                    assert forwarded == expected, (name, forwarded, expected)
                    assert members == ([entry.split("=",1) for entry in expected.split(",")] if expected else [])
                    print(json.dumps(dict(case=name, received=received, members=members, injected=forwarded),separators=(",",":")))
        finally:
            server.stop(0).wait()
