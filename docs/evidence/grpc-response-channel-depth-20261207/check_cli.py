#!/usr/bin/env python3
"""Exercise the public benchmark CLI and read the effective depth from READY."""
import argparse
import os
import select
import subprocess as sp

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('binary')
    binary=ap.parse_args().binary
    env=dict(os.environ,TOKIO_WORKER_THREADS='2')
    for role in ('native','tonic'):
        for flags,expected in [([],8),(['--response-channel-depth','1'],1),
                               (['--response-channel-depth=16'],16),(['--response-channel-depth=64'],64)]:
            cmd=[binary,'load-server','--port=0','--codec=prost',f'--transport={role}',*flags]
            with sp.Popen(cmd,env=env,stdout=sp.PIPE,text=True) as server:
                try:
                    assert select.select([server.stdout],[],[],5)[0]
                    ready=server.stdout.readline().strip()
                    assert ready.startswith('READY ')
                    fields=dict(x.split('=',1) for x in ready.split()[1:])
                    assert fields['transport']==role and int(fields['response_channel_depth'])==expected
                finally:
                    server.terminate()
                    server.wait(timeout=3)
    rejected=[('load-server','--codec=prost',s) for s in
              ('--response-channel-depth=0','--response-channel-depth=65','--response-channel-depth=-1','--response-channel-depth=bad','--response-channel-depth')]
    rejected.extend([('load','--codec=prost','--response-channel-depth=8'),('load-server','--codec=pbrs','--response-channel-depth=8')])
    for args in rejected:
        p=sp.run([binary,*args],env=env,stdout=sp.PIPE,stderr=sp.STDOUT,text=True,timeout=5)
        assert p.returncode!=0 and '--response-channel-depth' in p.stdout,(args,p.returncode,p.stdout)
    print('8 accepted server configurations and 7 rejected command lines')
if __name__=='__main__':main()
