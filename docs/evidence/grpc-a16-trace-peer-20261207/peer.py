"""Replay grpcio ↔ native binary-log trace metadata through a pass-through TCP relay."""
from concurrent.futures import ThreadPoolExecutor
import base64
from collections import defaultdict
import importlib.util
import json
from pathlib import Path
import select
import socket
import subprocess
import sys
import threading
import hpack

assert hpack.__version__ == "4.1.0"
logger_file = Path("grpc/binlog/v1/binarylog_pb2.py")
spec = importlib.util.spec_from_file_location("a16_log_schema", logger_file)
schema = importlib.util.module_from_spec(spec)
spec.loader.exec_module(schema)
methods = ["trace", "control"]
ordinary = {"request": ("x-request-bin", b"\x01\xff"), "header": ("x-header-bin", b"\x02\xff"),
            "trailer": ("x-trailer-bin", b"\x03\xff")}
trace = {"request": [b"\x00\xff\x01",b"\x02\x00"], "header": [b"\x00\xfe\x11",b"\x12\x00"],
         "trailer": [b"\x00\xfd\x21",b"\x22\x00"]}
def supplied(kind, method):
    values = trace[kind][:1] if method == "trace" else trace[kind]
    return ([("grpc-trace-bin", v) for v in values]
            + ([ordinary[kind]] if method == "control" else []))

class Tap:
    """Copy one locally owned plaintext connection unchanged, retaining each byte direction."""
    def __init__(self, server):
        self.target = ("127.0.0.1", int(server.split(":")[-1]))
        self.listener = socket.create_server(("127.0.0.1",0))
        self.addr = f"127.0.0.1:{self.listener.getsockname()[1]}"
        self.raw = [bytearray(),bytearray()]
        self.error = None
        self.thread = threading.Thread(target=self.forward,daemon=True)
        self.thread.start()
    def forward(self):
        try:
            with self.listener, self.listener.accept()[0] as front, socket.create_connection(self.target) as back:
                sockets = [front,back]
                while True:
                    ready, _, _ = select.select(sockets,[],[],12)
                    if not ready:
                        raise TimeoutError("loopback capture stalled")
                    for s in ready:
                        i=sockets.index(s)
                        data = s.recv(65536)
                        if not data:
                            return
                        self.raw[i].extend(data)
                        sockets[1-i].sendall(data)
        except Exception as e:
            self.error=e
    def join(self):
        self.thread.join(14)
        if self.error: raise self.error
        assert not self.thread.is_alive()
        return

def decode_tap(raw):
    result=defaultdict(dict)
    for direction,data in enumerate(raw):
        if direction==0:
            preface=b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"
            assert data.startswith(preface)
            data=data[len(preface):]
        decoder=hpack.Decoder()
        blocks={}
        while data:
            assert len(data)>=9
            size=int.from_bytes(data[:3],"big")
            frame,flags=data[3:5]
            stream=int.from_bytes(data[5:9],"big")&0x7fffffff
            payload=data[9:9+size]
            assert len(payload)==size
            data=data[9+size:]
            if frame not in (1,9): continue
            if frame==1:
                assert stream not in blocks
                if flags&8:
                    pad=payload[0]
                    payload=payload[1:len(payload)-pad]
                if flags&32: payload=payload[5:]
                blocks[stream]=bytearray()
            blocks[stream].extend(payload)
            if not flags&4: continue
            pairs = decoder.decode(bytes(blocks.pop(stream)), raw=True)
            kind=("request" if direction==0 else
                  "trailer" if any(k==b"grpc-status" for k,_ in pairs) else "header")
            assert kind not in result[stream]
            selected={}
            for key, value in pairs:
                if key==b"grpc-trace-bin" or key.startswith(b"x-"):
                    name=key.decode("ascii")
                    # This fixture's channels do not negotiate C-core's raw binary extension.
                    for item in value.split(b","):
                        raw=item.strip()
                        selected.setdefault(name,[]).append(base64.b64decode(raw+b"="*(-len(raw)%4),validate=True).hex())
            result[stream][kind]=selected
        assert not blocks
    return [v for _,v in sorted(result.items())]

def peer_server(request, context):
    value = next(m for m in methods if request == b"\x0a"+bytes([len(m)])+m.encode())
    metadata=list(context.invocation_metadata())
    assert not any(key=="grpc-trace-bin" for key,_ in metadata)
    if value=="control": assert ordinary["request"] in metadata
    context.send_initial_metadata(supplied("header", value))
    context.set_trailing_metadata(supplied("trailer", value))
    return b"\x0a\x02ok"

def python_server(cap):
    import grpc
    assert grpc.__version__ == "1.84.0"
    with ThreadPoolExecutor(max_workers=1) as pool:
        server=grpc.server(pool)
        server.add_generic_rpc_handlers([grpc.method_handlers_generic_handler("trace.Peer", {
            "Echo": grpc.unary_unary_rpc_method_handler(peer_server)})])
        port=server.add_insecure_port("127.0.0.1:0")
        assert port>0
        server.start()
        try:
            tap=Tap(str(port))
            output=subprocess.check_output(["./native","client",cap,tap.addr],text=True,timeout=12)
            tap.join()
            return output,tap.raw
        finally: server.stop(0).wait()

def python_client(cap):
    import grpc
    assert grpc.__version__ == "1.84.0"
    with subprocess.Popen(["./native","server",cap],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as proc:
        try:
            tap=Tap(proc.stdout.readline().strip())
            with grpc.insecure_channel(tap.addr) as channel:
                call=channel.unary_unary("/trace.Peer/Echo")
                for m in methods:
                    reply, c = call.with_call(b"\x0a"+bytes([len(m)])+m.encode(),metadata=supplied("request",m),timeout=5)
                    assert reply == b"\x0a\x02ok"
                    if m=="control":
                        assert ordinary["header"] in c.initial_metadata() and ordinary["trailer"] in c.trailing_metadata()
            output=proc.communicate("\n",timeout=8)[0]
            assert proc.returncode==0
            tap.join()
            return output,tap.raw
        finally:
            if proc.poll() is None: proc.kill()

def analyze(role, cap, output, wire):
    logs=defaultdict(dict)
    tag={"client_header":"request","server_header":"header","trailer":"trailer"}
    for line in output.splitlines():
        entry=schema.GrpcLogEntry.FromString(bytes.fromhex(line))
        assert entry.logger==getattr(schema.GrpcLogEntry,"LOGGER_"+role.upper())
        payload=entry.WhichOneof("payload")
        kind=tag[payload]
        assert entry.type==getattr(schema.GrpcLogEntry,"EVENT_TYPE_"+{"request":"CLIENT_HEADER","header":"SERVER_HEADER","trailer":"SERVER_TRAILER"}[kind])
        assert kind not in logs[entry.call_id]
        metadata={}
        for item in getattr(entry,payload).metadata.entry:
            metadata.setdefault(item.key,[]).append(item.value.hex())
        logs[entry.call_id][kind]={"metadata":metadata,"truncated":entry.payload_truncated}
    assert len(logs)==len(wire)==2
    results=[]
    for method,logs_for_call,wire_for_call in zip(methods,logs.values(),wire,strict=True):
        received={"request"} if role=="server" else {"header","trailer"}
        assert logs_for_call.keys()==wire_for_call.keys()=={"request","header","trailer"}
        for kind in ("request","header","trailer"):
            w=wire_for_call[kind]
            actual=logs_for_call[kind]
            known={}
            if kind in received:
                # grpcio 1.84.0 puts only the last supplied trace value on this hop.
                known["grpc-trace-bin"]=[trace[kind][0 if method=="trace" else -1].hex()]
            if method=="control":
                key, value=ordinary[kind]
                known[key]=[value.hex()]
            assert w==known,(role,cap,method,kind,w,known)
            expected={k:(v if k=="grpc-trace-bin" else [b"[REDACTED]".hex() if cap=="full" else "" for _ in v]) for k,v in w.items()}
            if kind not in received: assert "grpc-trace-bin" not in expected
            assert actual=={"metadata":expected,"truncated":method=="control" and cap=="zero"},(role,cap,method,kind,w,actual,expected)
        results.append(dict(native=role,cap=cap,call=method,wire=wire_for_call,log=logs_for_call))
    return results

def main():
    import argparse
    parser=argparse.ArgumentParser(description=__doc__)
    group=parser.add_mutually_exclusive_group()
    group.add_argument("--save",type=Path,help="save original HTTP/2 bytes and encoded native logs")
    group.add_argument("--replay",type=Path,help="decode a saved capture without starting peers")
    a=parser.parse_args()
    captured=json.loads(a.replay.read_text()) if a.replay else []
    assert not a.replay or len(captured)==4
    for index,(cap,role) in enumerate((c,r) for c in ("full","zero") for r in ("server","client")):
        if a.replay:
            item=captured[index]
            assert (item["cap"],item["role"])==(cap,role)
            out="\n".join(item["records"])
            raw=[bytes.fromhex(b) for b in item["h2"]]
        else:
            out,raw=(python_client if role=="server" else python_server)(cap)
            captured.append(dict(role=role,cap=cap,records=out.splitlines(),h2=[b.hex() for b in raw]))
        for row in analyze(role,cap,out,decode_tap(raw)):
            print(json.dumps(row,sort_keys=True,separators=(",",":")))
    if a.save:
        a.save.write_text(json.dumps(captured,separators=(",",":"))+"\n")

if __name__=="__main__":
    main()
