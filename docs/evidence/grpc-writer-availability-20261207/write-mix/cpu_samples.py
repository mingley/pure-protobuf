#!/usr/bin/env python3
"""Linux/x86-64 userspace task-clock samples on the three existing server threads."""
import argparse
from bisect import bisect_right
from collections import Counter
import ctypes
import fcntl
import hashlib
import json
import mmap
import os
from pathlib import Path
import platform
import re
import struct
import subprocess as sp
import tempfile
from packet_io import put

PERIOD = 250_000  # user CPU nanoseconds, not elapsed time
EVENT_OPEN = 298  # x86-64 Linux
PAGE_SIZE = os.sysconf('SC_PAGE_SIZE')

def thread_stats(pid):
    result = {}
    for task in Path(f'/proc/{pid}/task').iterdir():
        status = dict(line.split(':',1) for line in (task/'status').read_text().splitlines() if ':' in line)
        result[int(task.name)] = {
            'name': status['Name'].strip(),
            'voluntary': int(status['voluntary_ctxt_switches']),
            'involuntary': int(status['nonvoluntary_ctxt_switches']),
            'schedstat': list(map(int,(task/'schedstat').read_text().split())),
        }
    return result

class Ring:
    def __init__(self, tid):
        assert platform.machine() == 'x86_64'
        attr = ctypes.create_string_buffer(64)
        # PERF_TYPE_SOFTWARE/TASK_CLOCK, PERF_SAMPLE_IP; disabled, exclude kernel/hypervisor.
        struct.pack_into('=IIQQQQQ',attr,0,1,64,1,PERIOD,1,0,1|(1<<5)|(1<<6))
        libc = ctypes.CDLL(None,use_errno=True)
        self.fd = libc.syscall(EVENT_OPEN,ctypes.byref(attr),tid,-1,-1,0)
        if self.fd < 0:
            err = ctypes.get_errno()
            raise OSError(err,os.strerror(err))
        try:
            self.mem = mmap.mmap(self.fd,65*PAGE_SIZE,flags=mmap.MAP_SHARED,prot=mmap.PROT_READ|mmap.PROT_WRITE)
        except Exception:
            os.close(self.fd)
            raise

    def ips(self):
        # Called only after disabling all events; producer is quiescent.
        head, tail, offset, size = struct.unpack_from('=QQQQ',self.mem,1024)
        assert tail == 0 and 0 <= head <= size, (head,tail,size)
        pos = 0
        result = []
        while pos < head:
            kind, misc, n = struct.unpack_from('=IHH',self.mem,offset+pos)
            assert n >= 8 and pos+n <= head
            if kind != 9 or (misc & 7) != 2 or n != 16:
                raise ValueError(f'unexpected perf record (loss/throttle or non-user record): {kind},{misc},{n}')
            result.append(struct.unpack_from('=Q',self.mem,offset+pos+8)[0])
            pos += n
        return result

    def close(self):
        self.mem.close()
        os.close(self.fd)

def maps(pid):
    items = []
    for row in Path(f'/proc/{pid}/maps').read_text().splitlines():
        extent,perm,offset,_,_,*paths = row.split(maxsplit=5)
        if 'x' in perm:
            start,end = [int(v,16) for v in extent.split('-')]
            items.append((start,end,int(offset,16),paths[0] if paths else '[anonymous]'))
    return items

def symbols(binary):
    listing = sp.check_output(['nm','-nS','--demangle','--defined-only',binary], text=True)
    table = {}
    for line in listing.splitlines():
        m = re.fullmatch(r'([a-fA-F0-9]+) ([a-fA-F0-9]+) [TtWw] (.+)',line)
        if m:
            start,size,name = m.groups()
            table[int(start,16)] = (int(size,16),name)
    headers = sp.check_output(['readelf','-lW',binary],text=True)
    loads = []
    for line in headers.splitlines():
        fields=line.split()
        if fields[:1]==['LOAD'] and 'E' in fields[6:-1]:
            file_offset,vaddr,_,file_size=map(lambda s:int(s,16),fields[1:5])
            loads.append((file_offset,file_offset+file_size,vaddr))
    assert len(table)>100 and loads
    return sorted(table),table,loads

def locate(ip,images,binary,symtab):
    starts,table,loads=symtab
    for lo,hi,base,path in images:
        if lo<=ip<hi:
            if path != str(binary):
                return '@'+Path(path).name
            offset=ip-lo+base
            for f_lo,f_hi,at in loads:
                if f_lo<=offset<f_hi:
                    va=at+offset-f_lo
                    idx=bisect_right(starts,va)-1
                    if idx>=0 and va<starts[idx]+table[starts[idx]][0]:
                        return format(starts[idx],'x')
            return '@binary-unresolved'
    return '@outside-maps'

def run(binary,spec,symtab):
    block,kind,msgs=spec
    reply=1009 if msgs==4 else 244
    common=['--codec=prost','--compression=identity','--payload-pattern=noise','--payload-seed=7',
            '--req-bytes=1024',f'--resp-bytes={reply}']
    env=dict(os.environ,TOKIO_WORKER_THREADS='2')
    with tempfile.TemporaryDirectory() as tmp, sp.Popen(
        ['taskset','-c','1',binary,'load-server','--port=0',f'--transport={kind}',*common],
        env=env,stdout=sp.PIPE,text=True) as server:
        rings={}
        try:
            ready=server.stdout.readline().strip()
            assert ready.startswith('READY ') and 'payload_validation=full-body' in ready
            addr=dict(x.split('=',1) for x in ready.split()[1:])['addr']
            # Load startup may have created any number of threads. Enumerate and
            # attach to every live server thread, verify the set again at teardown.
            before=thread_stats(server.pid)
            images=maps(server.pid)
            for tid in before:
                rings[tid]=Ring(tid)
            for ring in rings.values():fcntl.ioctl(ring.fd,0x2400,0)
            out=Path(tmp)/'metrics.json'
            n=32768
            cmd=['taskset','-c','0',binary,'load','--transport=native','--shape=server_stream',
                 f'--stream-msgs={msgs}','--connections=1','--max-in-flight=8','--distribution=closed',
                 f'--rpc-count={n}','--duration-secs=30','--first-response-latency',f'--server_addr={addr}',
                 f'--output={out}',*common]
            sp.run(cmd,check=True,timeout=40,env=env,stdout=sp.DEVNULL)
            for ring in rings.values():fcntl.ioctl(ring.fd,0x2401,0)
            after=thread_stats(server.pid)
            assert set(before)==set(after), (before,after)
            metrics=json.loads(out.read_text())
            good=('offered_rpcs','dispatched_rpcs','completed_rpcs','successful_rpcs','first_response_samples')
            bad=('timeouts','unfinished_rpcs','failed_rpcs','queue_overflows','unstarted_rpcs')
            assert all(metrics[k]==n for k in good) and all(metrics[k]==0 for k in bad) and not metrics['status_errors']
            result=[]
            all_samples=Counter()
            for tid,ring in rings.items():
                ips=ring.ips()
                unit=Counter(locate(ip,images,binary,symtab) for ip in ips)
                all_samples.update(unit)
                s0,s1=before[tid],after[tid]
                result.append(dict(name=s1['name'],samples=len(ips),voluntary=s1['voluntary']-s0['voluntary'],
                                   involuntary=s1['involuntary']-s0['involuntary'],
                                   schedstat=[b-a for a,b in zip(s0['schedstat'],s1['schedstat'])]))
            return {'spec':spec,'client':{k:metrics[k] for k in (*good,*bad)},'threads':result,'functions':all_samples}
        finally:
            for ring in rings.values():ring.close()
            server.terminate()
            server.wait(timeout=3)

def schedule():
    for block in (0,1):
        for msgs in ((4,16) if block==0 else (16,4)):
            for kind in (('native','tonic') if (block+(msgs==16))%2==0 else ('tonic','native')):
                yield block+1,kind,msgs

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--base',required=True,type=Path)
    ap.add_argument('--out',type=Path,default=Path(__file__).with_name('profile.json.gz'))
    args=ap.parse_args()
    binary=args.base.resolve()
    symtab=symbols(binary)
    doc={'source':'84a79e840bca6f58665ed1d275e9dd1063036c75','binary_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),
         'period_user_ns':PERIOD,'kernel':platform.release(),'cpu_client':0,'cpu_server':1,
         'perf_event_paranoid':Path('/proc/sys/kernel/perf_event_paranoid').read_text().strip(),'cells':[]}
    for spec in schedule():
        cell=run(binary,spec,symtab)
        doc['cells'].append(cell)
        print(spec,sum(cell['functions'].values()),flush=True)
        needed={k for c in doc['cells'] for k in c['functions'] if not k.startswith('@')}
        doc['symbols']={k:symtab[1][int(k,16)][1] for k in sorted(needed)}
        put(args.out, doc)
if __name__=='__main__':
    main()
