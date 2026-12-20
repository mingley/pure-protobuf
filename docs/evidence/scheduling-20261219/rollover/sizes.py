"""Check protobuf widths independently with protoc, before any gRPC or HTTP/2 framing."""
import subprocess

for n in (53, 54, 55):
    for kind, body in [
        ("Request", f'response_parameters {{ size: {n-4} }} payload {{ body: "{"x" * (n-8)}" }}'),
        ("Response", f'payload {{ body: "{"x" * (n-4)}" }}'),
    ]:
        wire = subprocess.check_output(
            ["protoc", "-Iproto", "--encode=grpc.testing.StreamingOutputCall" + kind,
             "proto/grpc/testing/messages.proto"], input=body.encode())
        assert len(wire) == n
        print(kind, len(wire), len(wire) + 5, len(wire) + 14)
