import csv
import hashlib
import json
import os
from pathlib import Path
import random
import statistics
import subprocess
root = Path(__file__).resolve().parent
os.sched_setaffinity(0, {int(os.environ.get('BENCH_CPU', '4'))})

def throttle():
    return {key: int(value) for key, value in (line.split() for line in Path('/sys/fs/cgroup/cpu.stat').read_text().splitlines()) if key in {'nr_throttled', 'throttled_usec'}}

def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
cases = [('pbrs', size, 'range') for size in (0, 1, 16, 256)]
cases += [('pbrs', 16, 'parse'), ('prost', 16, 'range')]
variants = ['base', 'candidate-offset', 'candidate', 'base-offset']
shuffle_order = random.Random(712002)
start = throttle()
values = {}
with (root / 'cross.csv').open('w') as out:
    writer = csv.writer(out)
    writer.writerow(['block', 'position', 'backend', 'size', 'operation', 'variant', 'iterations', 'cpu_ns', 'wall_ns'])
    for block in range(8):
        order = cases.copy()
        shuffle_order.shuffle(order)
        for backend, size, operation in order:
            first_index = (block + cases.index((backend, size, operation))) % 4
            run_order = variants[first_index:] + variants[:first_index]
            if block >= 4:
                run_order.reverse()
            iterations = 8000000 if size == 0 else 250000 if size == 256 else 600000
            for position, variant in enumerate(run_order):
                cpu, wall = map(int, subprocess.check_output([str(root / (variant + '.bin')), backend, str(size), operation, str(iterations)], text=True).split())
                writer.writerow([block, position, backend, size, operation, variant, iterations, cpu, wall])
                out.flush()
                values[block, backend, size, operation, variant] = cpu / iterations
end = throttle()
for backend, size, operation in cases:
    for base, candidate_variant in [('base', 'candidate'), ('base-offset', 'candidate-offset'), ('base', 'candidate-offset'), ('base-offset', 'candidate')]:
        baseline_times = [values[block, backend, size, operation, base] for block in range(8)]
        candidate_times = [values[block, backend, size, operation, candidate_variant] for block in range(8)]
        ratios = [candidate / baseline for baseline, candidate in zip(baseline_times, candidate_times)]
        print(f'{backend} {size} {operation} {base}/{candidate_variant} base={statistics.median(baseline_times):.3f} candidate={statistics.median(candidate_times):.3f} ratio={statistics.median(ratios):.3f} wins={sum((candidate < 1 for candidate in ratios))}/8')
print('throttling delta', {key: end[key] - start[key] for key in start})
meta = {'source': '715f3b0c9f195e07fa757053d59ca8fb498694da', 'sha256': {value: sha(root / (value + '.bin')) for value in variants}, 'cpu': list(os.sched_getaffinity(0)), 'kernel': os.uname().release, 'throttling_delta': {key: end[key] - start[key] for key in start}, 'samples_sha256': sha(root / 'cross.csv')}
(root / 'cross-provenance.json').write_text(json.dumps(meta, indent=2) + '\n')
