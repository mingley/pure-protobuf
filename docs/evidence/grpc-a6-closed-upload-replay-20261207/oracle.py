"""Input replay probe against grpcio 1.84.0 on loopback."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json,os,socket,subprocess,sys,threading,time
import grpc

assert grpc.__version__=="1.84.0"
PARTS=(b"\x0a\x01a",b"\x0a\x01b")
REPLY=b"\x0a\x02ok"
CASES=(("preclosed","recover"),("live","recover"),("preclosed","committed"),
       ("preclosed","refusal"),("preclosed","positive"),("preclosed","exhaust"))
def run(client,style,mode):
    arrivals=[]
    first=threading.Event()
    config=json.dumps({"methodConfig":[{"name":[{"service":"oracle.Input","method":"Upload"}],
       "retryPolicy":{"maxAttempts":2,"initialBackoff":"0.025s","maxBackoff":"0.025s","backoffMultiplier":1,
                      "retryableStatusCodes":["UNAVAILABLE"]}}]})
    def upload(requests,context):
        history=dict(context.invocation_metadata()).get("grpc-previous-rpc-attempts")
        arrivals.append(history)
        assert next(requests)==PARTS[0]
        first.set()
        assert tuple(requests)==PARTS[1:]
        if history is None or mode=="exhaust":
            if mode=="committed":context.send_initial_metadata((("x-stage","open"),))
            if mode in ("refusal","positive"):context.set_trailing_metadata((("grpc-retry-pushback-ms","-1" if mode=="refusal" else "25"),))
            context.abort(grpc.StatusCode.UNAVAILABLE,"scripted")
        return REPLY
    def release(listener):
        conn,_=listener.accept()
        with conn:
            assert first.wait(5),"first request was not delivered with producer still open"
            conn.sendall(b'R')
    with socket.socket() as listener,ThreadPoolExecutor(max_workers=5) as pool:
        listener.bind(("127.0.0.1",0));listener.listen(1);listener.settimeout(10)
        sync=listener.getsockname()
        if style=="live":gate=pool.submit(release,listener)
        srv=grpc.server(pool)
        srv.add_generic_rpc_handlers((grpc.method_handlers_generic_handler("oracle.Input",{"Upload":grpc.stream_unary_rpc_method_handler(upload)}),))
        port=srv.add_insecure_port("127.0.0.1:0");address=f"127.0.0.1:{port}";srv.start()
        try:
            if client=="grpcio":
                def inputs():
                    yield PARTS[0]
                    if style=="live":
                        with socket.create_connection(sync,timeout=5) as conn:assert conn.recv(1)==b'R'
                    yield PARTS[1]
                with grpc.insecure_channel(address,options=(("grpc.enable_retries",1),("grpc.service_config",config))) as ch:
                    try:
                        reply=ch.stream_unary("/oracle.Input/Upload")(inputs() if style=="live" else iter(PARTS),timeout=8)
                        assert reply==REPLY;result="OK"
                    except grpc.RpcError as error:
                        assert (error.code(),error.details())==(grpc.StatusCode.UNAVAILABLE,"scripted"),error
                        result="UNAVAILABLE"
            else:
                cmd=[client] if client!="java" else ["java","-XX:ActiveProcessorCount=1","-cp",os.environ['INPUT_PEER_CP'],"ReplayPeer"]
                result=subprocess.check_output([*cmd,address,f"{sync[0]}:{sync[1]}",style,config],text=True,timeout=15).strip()
            if style=="live":gate.result(timeout=1)
        finally:srv.stop(0).wait()
    assert arrivals in ([None],[None,"1"]) and result in ("OK","UNAVAILABLE")
    print(json.dumps({"source":style,"response":mode,"status":result,"previous":arrivals}),flush=True)
if len(sys.argv)==2:
    for case in CASES:subprocess.run([sys.executable,__file__,sys.argv[1],*case],check=True)
else:run(*sys.argv[1:])
