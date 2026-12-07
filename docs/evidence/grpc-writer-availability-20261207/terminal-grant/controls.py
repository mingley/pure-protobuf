#!/usr/bin/env python3
"""Run public cancellation/streaming controls and an existing mixed-client fairness smoke."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile

def main():
    ap=argparse.ArgumentParser(__doc__)
    for arg in ('base','candidate','interop','repo','out'):ap.add_argument('--'+arg,type=Path,required=True)
    a=ap.parse_args()
    native_client=a.interop.resolve()
    env=dict(os.environ,TOKIO_WORKER_THREADS='2')
    doc={'interop_sha256':hashlib.sha256(native_client.read_bytes()).hexdigest(),'cells':[]}
    for block,order in enumerate([('base','candidate'),('candidate','base')],1):
        for name in order:
            binary=getattr(a,name).resolve()
            row={'endpoint':name,'block':block,'interop':{}}
            with sp.Popen(['taskset','-c','1',str(binary),'load-server','--port=0','--transport=native','--codec=prost','--reply-gap-ms=50'],
                          stdout=sp.PIPE,text=True,env=env) as server:
                try:
                    ready=server.stdout.readline().strip()
                    assert ready.startswith('READY ') and 'reply_gap_ms=50' in ready
                    port=dict(field.split('=',1) for field in ready.split()[1:])['port']
                    for case in ('cancel_after_first_response','large_unary','server_streaming'):
                        rpc=sp.run(['taskset','-c','0',str(native_client),f'-server_port={port}',f'-test_case={case}'],capture_output=True,
                                   text=True,env=env,timeout=10)
                        row['interop'][case]={'exit':rpc.returncode,'stdout':rpc.stdout.strip(),'stderr':rpc.stderr.strip()}
                        assert rpc.returncode==0 and rpc.stdout.strip()=='Passed',row
                finally:
                    server.terminate();server.wait(timeout=3)
            with tempfile.TemporaryDirectory() as tmp:
                output=Path(tmp)/'fair.json'
                sp.run(['taskset','-c','0,1',str(binary),'fairness','--smoke','--scenario',str(a.repo/'rpc-bench/scenarios/fairness.json'),
                        '--output',str(output)],env=env,stdout=sp.DEVNULL,check=True,timeout=22)
                m=json.loads(output.read_text())
                row['small_overlapped']=m['small_calls_while_bulk_in_flight']
                row['classes']={name: {k: v for k, v in values.items()
                                       if k not in ('latency_samples_nanos', 'scheduling_lag_samples_nanos')}
                                for name, values in m['per_workload_class'].items()}
                row['qualified']=m['qualification']['qualified']
                assert row['small_overlapped']>0 and not row['qualified']
            doc['cells'].append(row)
            a.out.write_text(json.dumps(doc,indent=1)+'\n')
if __name__=='__main__':main()
