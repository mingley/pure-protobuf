#!/usr/bin/env python3
"""Use the committed peer-read verifier on the same two server queue depths."""
import argparse
import importlib.util
from pathlib import Path
import shlex
import sys
import tempfile
from screen import put

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--repo',type=Path,required=True)
    ap.add_argument('--binary',type=Path,required=True)
    ap.add_argument('--out',type=Path,default=Path(__file__).with_name('wire.json.gz'))
    a=ap.parse_args()
    old=a.repo/'docs/evidence/grpc-writer-availability-20261207/terminal-grant/screen.py'
    spec=importlib.util.spec_from_file_location('verified_writer_run',old)
    harness=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(harness)
    sys.path.insert(0,str(a.repo/'docs/evidence/grpc-stream-shapes-20261203'))
    import fd_writes, h2_frames
    parse_bytes = h2_frames.socket_bytes
    def socket_bytes(name, args, result):
        # strace can leave whitespace before a resumed syscall's closing paren.
        # Normalize only that delimiter; the checker still verifies each iovec
        # length, declared count, written prefix and independent peer bytes.
        if name == 'writev':
            import re
            args = re.sub(r'(\], [0-9]+)\s+\)(?=\s+=)', r'\1)', args, count=1)
        return parse_bytes(name, args, result)
    h2_frames.socket_bytes = socket_bytes
    binary=a.binary.resolve(strict=True)
    cells=[]
    with tempfile.TemporaryDirectory() as tmp:
        server=Path(tmp)/'server'
        for block,n in ((1,32),(2,64)):
            for msgs in ((16,4) if block==1 else (4,16)):
                for role in (('native','tonic') if block==1 else ('tonic','native')):
                    for depth in ((8,16) if block==1 else (16,8)):
                        server.write_text('#!/bin/sh\nexec '+shlex.quote(str(binary))+' "$@" --response-channel-depth='+str(depth)+'\n')
                        server.chmod(0o700)
                        row=harness.capture(binary,server,(block,role,msgs,8,n,0),'wire',(fd_writes,h2_frames))
                        row['depth']=depth
                        cells.append(row)
                        put(a.out,{'binary_sha256':harness.digest(binary.read_bytes()),'cells':cells})

if __name__=='__main__':
    main()
