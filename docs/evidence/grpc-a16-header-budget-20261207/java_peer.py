"""Capture records from grpc-java's public BinaryLog on live calls to grpcio."""
import json
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor

import grpc

from native_peer import BASE, CAPS, PATH, REPLY, REQUEST


def test():
    def handler(request, context):
        assert request == REQUEST
        received = list(context.invocation_metadata())
        assert all(pair in received for pair in BASE)
        context.send_initial_metadata([*BASE, ('grpc-trace-bin', bytes([0, 2]))])
        context.set_trailing_metadata([*BASE, ('grpc-trace-bin', bytes([0, 3]))])
        return REPLY

    with ThreadPoolExecutor(max_workers=2) as pool:
        server = grpc.server(pool)
        _, service, name = PATH.split('/')
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler(
            service, {name: grpc.unary_unary_rpc_method_handler(handler)}
        )])
        port = server.add_insecure_port('127.0.0.1:0')
        server.start()
        try:
            for cap in CAPS:
                result = subprocess.check_output([
                    'java', '-XX:ActiveProcessorCount=1', '-cp', os.environ['JAVA_PEER_CP'],
                    'HeaderPeer', f'127.0.0.1:{port}', str(cap)
                ], text=True, timeout=8)
                records = result.splitlines()
                assert len(records) == 3
                for record in records:
                    print(json.dumps({'cap': cap, 'entry': record}), flush=True)
        finally:
            server.stop(0).wait()


if __name__ == '__main__':
    assert grpc.__version__ == '1.84.0'
    test()
