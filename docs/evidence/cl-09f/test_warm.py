"""Verify order, freshness, RPC accounting and peer separation without building a binary."""
from collections import Counter
from copy import deepcopy
import gzip
import json
from itertools import permutations
import unittest

import warm


class Warm(unittest.TestCase):
    def test_every_position_and_predecessor(self):
        jobs = list(warm.schedule(False))
        self.assertEqual(len(jobs), 96)
        for name in ('unary', 'tls'):
            for offset in (0, 4, 8):
                groups = [[arm for i, _, case, arm in jobs if i == j and case == name]
                          for j in range(offset, offset+4)]
                for column in zip(*groups, strict=True):
                    self.assertCountEqual(column, warm.ARMS)
                previous = Counter(pair for group in groups for pair in zip(group, group[1:]))
                self.assertEqual(previous, Counter(permutations(warm.ARMS, 2)))

    def test_reject_mixed_or_incomplete_cells(self):
        archive = json.loads(gzip.decompress((warm.HERE/'warm.json.gz').read_bytes()))
        job = next(warm.schedule(False))
        original = archive['rows'][0]
        warm.validate(original, job)
        for change in (lambda r: r['metrics'].update(warmup_successful_rpcs=0),
                       lambda r: r['cell'].update(pair=['tonic','prost','tonic','prost']),
                       lambda r: r['cell'].update(tls=False),
                       lambda r: r['metrics'].update(failed_rpcs=1),
                       lambda r: r['metrics'].update(duration_nanos=0),
                       lambda r: r['metrics'].update(throughput_qps=1),
                       lambda r: r['metrics']['e2e_latency_nanos']['histogram'].update(total_count=1),
                       lambda r: r.update(server=[0, 0])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                row = deepcopy(original)
                change(row)
                warm.validate(row, job)


if __name__ == '__main__':
    unittest.main()
