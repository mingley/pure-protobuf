"""Exercise both native logging roles against public grpcio unary endpoints."""
from concurrent.futures import ThreadPoolExecutor
import json
import subprocess
import sys
import grpc

BASE = [('a', '1'), ('b-long', '12345'), ('c', '3'), ('d-bin', bytes([0,255,128]))]
REQUEST = b'\x0a\x01a'
REPLY = b'\x0a\x02ok'
PATH = '/trace.Peer/Echo'
CAPS = ('full', 0, 23, 22, 4, 94, 93)


def write_records(mode, cap, output):
    records = output.splitlines()
    assert len(records) == 3, records
    for record in records:
        print(json.dumps({'mode':mode, 'cap':cap, 'entry':record}), flush=True)


def receive_request(driver,cap):
    # The native server receives an on-wire trace and synthetic credential.
    proc = subprocess.Popen([driver,'server',str(cap)],stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE,text=True)
    try:
        with grpc.insecure_channel(proc.stdout.readline().strip()) as channel:
            value, call = channel.unary_unary(PATH).with_call(
                REQUEST,metadata=[*BASE,('authorization','fixture'),('grpc-trace-bin',b'\x00\x01')],timeout=5)
            assert value == REPLY
            assert all(pair in call.initial_metadata() and pair in call.trailing_metadata() for pair in BASE)
        output,_ = proc.communicate('\n',timeout=8)
        assert proc.returncode == 0
        write_records('server',cap,output)
    finally:
        if proc.poll() is None: proc.kill(); proc.wait()


def receive_response(driver,mode,cap):
    def handler(req,ctx):
        assert req == REQUEST
        observed = list(ctx.invocation_metadata())
        if mode in ('client','maskedbinary'):
            assert all(pair in observed for pair in BASE)
        else:
            assert ('authorization','fixture') in observed
            if mode == 'mask':
                assert ('x-mask','u') in observed and ('z','1') in observed
        ctx.send_initial_metadata([*BASE,('grpc-trace-bin',b'\x00\x02')])
        ctx.set_trailing_metadata([*BASE,('grpc-trace-bin',b'\x00\x03')])
        return REPLY
    with ThreadPoolExecutor(max_workers=2) as pool:
        server = grpc.server(pool)
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler('trace.Peer',
            {'Echo':grpc.unary_unary_rpc_method_handler(handler)})])
        port=server.add_insecure_port('127.0.0.1:0')
        server.start()
        try:
            output=subprocess.check_output([driver,mode,str(cap),f'127.0.0.1:{port}'],text=True,timeout=8)
            write_records(mode,cap,output)
        finally: server.stop(0).wait()


if __name__ == '__main__':
    assert grpc.__version__=='1.84.0'
    for cap in CAPS:
        receive_request(sys.argv[1],cap)
        receive_response(sys.argv[1],'client',cap)
    for cap in ('full',29,30):
        receive_response(sys.argv[1],'maskedbinary',cap)
    for cap in ('full',0,15,16):
        receive_response(sys.argv[1],'mask',cap)
    receive_response(sys.argv[1],'auth',0)
