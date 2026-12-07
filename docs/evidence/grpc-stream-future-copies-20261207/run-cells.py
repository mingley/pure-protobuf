"""Run selected endpoint cells from the prepared replay directory on CPU 4."""

import collections, gzip, json, os, pathlib, resource, subprocess as sp, time, sys, tempfile
from pathlib import Path
s = Path.cwd()
client = Path(os.environ['RPC_CLIENT']).resolve()

def run(variant, shape, count, cap=8, gap=0, shim=None, wire=False):
    nr, resp = {'unary': (1, 1024), 'four': (4, 1009), 'original': (4, 1024), 'sixteen': (16, 244)}[shape]
    env = dict(os.environ, TOKIO_WORKER_THREADS='2')
    with tempfile.TemporaryDirectory(dir=s) as name:
        t = Path(name)
        sc = ['taskset', '-c', '4', str(s / variant), 'load-server', '--resp-bytes=' + str(resp), f'--reply-gap-ms={gap}']
        if variant.startswith('release-'):
            sc += ['--transport=' + variant.removeprefix('release-'), '--codec=prost', '--port=0', '--compression=identity', '--req-bytes=1024', '--payload-pattern=noise', '--payload-seed=7', '--response-channel-depth=8']
        if shim:
            f = t / 'trace'
            f.touch()
            nrow = 65536 if shim == 'copies' else 16384
            os.truncate(f, 16 + nrow * 104)
            env.update(LD_PRELOAD=str(s / (shim + '.so')), RPC_ALLOCS=str(f))
        if wire:
            sc = ['strace', '-f', '-qq', '-y', '-s', '1', '-o', str(t / 'wire'), '-e', 'trace=accept4,write,writev,sendmsg,sendto', *sc]
        server = sp.Popen(sc, env=env, stdout=sp.PIPE, text=True)
        try:
            line = server.stdout.readline()
            assert line.startswith('READY '), line
            if wire:
                children = sp.check_output(["ps", "-o", "pid=", "--ppid", str(server.pid)], text=True).split()
                assert len(children) == 1, children
                pid = int(children[0])
            else:
                pid = server.pid

            def runtime():
                return sum((int(q.read_text().split()[0]) for q in Path(f'/proc/{pid}/task').glob('*/schedstat')))

            def cg():
                return dict(zip(*[iter(Path('/sys/fs/cgroup/cpu.stat').read_text().split())] * 2))

            def child():
                v = resource.getrusage(resource.RUSAGE_CHILDREN)
                return v.ru_utime + v.ru_stime
            if shim:
                import mmap, struct
                h = f.open('r+b')
                mem = mmap.mmap(h.fileno(), 0)
                mem[8:16] = struct.pack('=Q', 1)
            cmd = ['taskset', '-c', '4', str(client), 'load', '--transport=native', '--codec=prost', '--shape=' + ('unary' if shape == 'unary' else 'server_stream'), '--compression=identity', '--req-bytes=1024', '--resp-bytes=' + str(resp), '--stream-msgs=' + str(nr), '--payload-pattern=noise', '--payload-seed=7', '--connections=1', '--distribution=closed', '--max-in-flight=' + str(cap), '--duration-secs=12', '--warmup-rpcs=8', '--rpc-count=' + str(count), '--server_addr=' + dict((z.split('=', 1) for z in line.strip().split()[1:]))['addr'], '--output=' + str(t / 'out')]
            if shape != 'unary':
                cmd += ['--first-response-latency']
            ru0 = runtime()
            cl0 = child()
            cg0 = cg()
            start = time.time_ns()
            sp.run(cmd, env=dict(os.environ, TOKIO_WORKER_THREADS='2'), stdout=sp.DEVNULL, check=True, timeout=20)
            end = time.time_ns()
            cg1 = cg()
            cl1 = child()
            ru1 = runtime()
            m = json.loads((t / 'out').read_bytes())
            assert m['successful_rpcs'] == m['offered_rpcs'] == count and m['status_errors'] == {} and (m['warmup_successful_rpcs'] == 8) and (m['payload_validation'] == 'full-body')
            if shape != 'unary':
                assert m['first_response_samples'] == count
            r = dict(variant=variant, shape=shape, shim=shim, wire=wire, cap=cap, gap=gap, calls=count, server_ns=ru1 - ru0, client_s=cl1 - cl0, cgroup={k: int(cg1[k]) - int(x) for k, x in cg0.items()}, start=start, end=end, metrics=m)
            if shim:
                mem[8:16] = struct.pack('=Q', 0)
                used = struct.unpack_from('=Q', mem)[0]
                assert used < nrow
                bins = collections.Counter((struct.unpack_from('=Q', mem, 16 + i * 104)[0] & (1 << 63) - 1 for i in range(used)))
                r.update(entries=used, bytes=sum((k * v for k, v in bins.items())), sizes=dict(bins))
                mem.close()
                h.close()
            if wire:
                import signal, re
                os.kill(pid, signal.SIGTERM)
                server.wait(timeout=3)
                data = (t / 'wire').read_text()
                counts = collections.Counter()
                errors = collections.Counter()
                pending = {}
                sockets = collections.Counter()
                for line in data.splitlines():
                    tid, rest = line.lstrip().split(maxsplit=1)
                    start = re.match('(writev?|sendmsg|sendto)\\(\\d+<socket:\\[(\\d+)\\]>', rest)
                    if start:
                        method, sock = start.groups()
                        if '<unfinished ...>' in rest:
                            pending[tid] = (method, sock)
                            continue
                    elif tid in pending and '<... ' in rest and (' resumed>' in rest):
                        method, sock = pending.pop(tid)
                    else:
                        continue
                    result = re.search('= (-?\\d+)(?: (\\w+))?', rest)
                    assert result is not None, line
                    if int(result[1]) > 0:
                        counts[method] += 1
                        sockets[sock] += int(result[1])
                    else:
                        errors[result[2] or result[1]] += 1
                assert not pending
                r.update(socket_writes=dict(counts), socket_errors=dict(errors), socket_bytes=sorted(sockets.values()), accepts=len(re.findall('accept4\\(.*= \\d+<socket:', data)))
            return r
        finally:
            if server.poll() is None:
                server.terminate()
                server.wait(timeout=4)
mode = sys.argv[1] if len(sys.argv) > 1 else 'time'
if mode == 'time':
    jobs = [(v, k, 4096, 8, 0, None, False) for b in range(3) for k in (['unary', 'four', 'original', 'sixteen'] if b % 2 == 0 else ['sixteen', 'original', 'four', 'unary']) for v in (['stock', 'inline'] if (b + (k == 'four')) % 2 == 0 else ['inline', 'stock'])]
elif mode == 'count':
    jobs = [(v, 'four', n, 8, 0, h, False) for h in ['profile', 'copies'] for v, n in [('stock', 32), ('inline', 32), ('inline', 96), ('stock', 96)]]
elif mode == 'checks':
    jobs = [(v, 'four', 32, 8, 0, None, True) for v in ('stock', 'inline')] + [(v, 'four', 8, 1, 10, None, False) for v in ('stock', 'inline')]
elif mode == 'reference':
    jobs = [(v, 'original', 4096, 8, 0, None, False) for b in range(3) for v in (['release-native', 'release-tonic'] if b % 2 == 0 else ['release-tonic', 'release-native'])]
elif mode == 'reference-count':
    jobs = [(v, 'original', n, 8, 0, 'profile', False) for v, n in [('release-native', 32), ('release-tonic', 32), ('release-tonic', 96), ('release-native', 96)]]
elif mode == 'reference-wire':
    jobs = [(v, 'original', 32, 8, 0, None, True) for v in ['release-native', 'release-tonic']]
else:
    jobs = [('stock', 'four', 12, 4, 0, None, False)]
data = []
for job in jobs:
    r = run(*job)
    data.append(r)
    print(r['variant'], r['shape'], r['calls'], r['server_ns'], r.get('bytes'), flush=True)
    Path('result-' + mode + '.json.gz').write_bytes(gzip.compress(json.dumps(data, separators=(',', ':')).encode(), mtime=0))
