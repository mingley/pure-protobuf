"""Compare complete output bytes with protoc's official binarylog.proto encoder."""
import json, os, subprocess, sys
from pathlib import Path
from random import Random
repo=Path(sys.argv[1])
kinds={'client':('EVENT_TYPE_CLIENT_HEADER','client_header'),'server':('EVENT_TYPE_SERVER_HEADER','server_header'),
       'trailer':('EVENT_TYPE_SERVER_TRAILER','trailer')}
def q(b):
    return '"'+''.join('\\%03o'%c for c in b)+'"'
def lengths(n):
    return max(1,(n.bit_length()+6)//7)
def field(n):
    return 1+lengths(n)+n if n else 0
fixtures={(),(0,0),(0,0,0,0),(0,1,2,0),(0,0,1,0,0,1)}
for edge in [127,128,16383,16384]:
    for at in [edge-1,edge,edge+1]:
        fixtures.add((at,0))
        fixtures.add((0,at))
        for n in range(max(1,at-16),at+1):
            entry=field(n)
            group=1+lengths(entry)+entry
            if entry==at or group==at:fixtures.add((0,n))
rng=Random(16)
for _ in range(36):
    fixtures.add(tuple(rng.choice([0,1,2,7,30,100,127,128,139,777]) for _ in range(rng.randint(1,6)*2)))
ncase=0
for kind,(event,oneof) in kinds.items():
  for lens in [*sorted(fixtures), "unicode"]:
    entries=[]
    if lens == "unicode":
        entries = ['entry { key:'+q(key.encode())+' value:'+q(value)+' }' for key,value in [
            ("région☃", bytes([0,255,128])), ("β"*64, b""), ("", b"")]]
    for i,(k,v) in enumerate([] if lens == "unicode" else zip(lens[::2],lens[1::2])):
        data=bytes((j+i)%256 for j in range(v))
        entries.append('entry { key:'+q(b'k'*k)+' value:'+q(data)+' }')
    md='metadata {'+' '.join(entries)+'}' if entries else ''
    detail={'client':'method_name:"/demo.Echo/Call" authority:"localhost" timeout { nanos:250000000 }',
        'server':'', 'trailer':'status_code:14 status_message:"retry later" status_details:"\\000\\001\\200"'}[kind]
    body=f'timestamp {{ seconds:123 nanos:456 }} call_id:1 sequence_id_within_call:2 type:{event} logger:LOGGER_CLIENT {oneof} {{ {md} {detail} }}'
    canonical=subprocess.check_output(['protoc','--encode=grpc.binarylog.v1.GrpcLogEntry',
        '-I'+str(repo/'tests/frontend_corpus/proto/grpc'),'-I'+os.environ['PROTO_INCLUDE'],'grpc/binlog/v1/binarylog.proto'],input=body.encode())
    for version in ('before','after'):
        actual=subprocess.check_output(['./'+version,kind,('unicode' if lens=='unicode' else ','.join(map(str,lens)) or 'empty'),'dump'])
        assert actual==canonical,(version,kind,lens,len(canonical),len(actual))
    ncase+=1
print(ncase,'whole entries matched both encoders and protoc byte for byte')
