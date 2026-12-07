import csv
import hashlib
import json
import os
import random
import statistics
import subprocess
from pathlib import Path
root = Path(__file__).resolve().parent
os.sched_setaffinity(0, {int(os.environ.get('BENCH_CPU', '4'))})

def throttling():
    counters = dict((line.split() for line in Path('/sys/fs/cgroup/cpu.stat').read_text().splitlines()))
    return {key: int(counters[key]) for key in ('nr_throttled', 'throttled_usec')}
cases = [(0, 'range'), (1, 'range'), (16, 'range'), (256, 'range'), (3, 'array'), (3, 'vec'), (16, 'replace'), (16, 'parse')]
cells = [(size, operation, 'pbrs') for size, operation in cases] + [(size, 'range', 'prost') for size, operation in cases if operation == 'range']
shuffle_order = random.Random(1207)
start = throttling()
records = {}
with (root / 'confirm.csv').open('w') as file:
    writer = csv.writer(file)
    writer.writerow(('block', 'position', 'size', 'operation', 'backend', 'variant', 'iterations', 'cpu_ns', 'wall_ns'))
    for block in range(8):
        order = cells.copy()
        shuffle_order.shuffle(order)
        for size, operation, backend in order:
            run_order = ['base', 'candidate']
            if (block + cells.index((size, operation, backend))) % 2:
                run_order.reverse()
            iterations = 8000000 if size == 0 else 250000 if size == 256 else 600000
            for position, variant in enumerate(run_order):
                cpu_ns, wall_ns = map(int, subprocess.check_output([str(root / (variant + '.bin')), backend, str(size), operation, str(iterations)], text=True).split())
                writer.writerow((block, position, size, operation, backend, variant, iterations, cpu_ns, wall_ns))
                file.flush()
                records[block, size, operation, backend, variant] = cpu_ns / iterations
end = throttling()
for size, operation, backend in cells:
    baseline_times = [records[block, size, operation, backend, 'base'] for block in range(8)]
    candidate_times = [records[block, size, operation, backend, 'candidate'] for block in range(8)]
    ratios = [candidate / baseline for candidate, baseline in zip(candidate_times, baseline_times, strict=True)]
    print(f'{size} {operation} {backend} base={statistics.median(baseline_times):.3f} candidate={statistics.median(candidate_times):.3f} ratio={statistics.median(ratios):.3f} wins={sum((x < 1 for x in ratios))}/8 range={min(ratios):.3f}..{max(ratios):.3f}')
print('throttling delta', {key: end[key] - start[key] for key in start})
meta = {'source': '715f3b0', 'binary_sha256': {baseline: hashlib.sha256((root / (baseline + '.bin')).read_bytes()).hexdigest() for baseline in ('base', 'candidate')}, 'cpu': list(os.sched_getaffinity(0)), 'kernel': os.uname().release, 'throttling_delta': {key: end[key] - start[key] for key in start}, 'samples_sha256': hashlib.sha256((root / 'confirm.csv').read_bytes()).hexdigest()}
(root / 'confirm-provenance.json').write_text(json.dumps(meta, indent=2) + '\n')
