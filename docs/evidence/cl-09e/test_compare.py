import copy
import gzip
import json
import unittest

from compare import HERE, plan, validate


class Samples(unittest.TestCase):
    def setUp(self):
        self.job = next(plan(None))
        self.row = json.loads(gzip.decompress((HERE/'timing.json.gz').read_bytes()))['rows'][0]

    def test_wrong_shape_and_transport(self):
        validate(self.row, self.job, None)
        for key, value in [('shape', 'bidi'), ('tls', True), ('pair', ['tonic'] * 4)]:
            row = copy.deepcopy(self.row)
            row['cell'][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                validate(row, self.job, None)

    def test_missing_cpu_or_failed_rpc(self):
        self.row['ticks'] = [0, 0, 100]
        with self.assertRaises(ValueError):
            validate(self.row, self.job, None)
        self.row['ticks'] = [5, 1, 100]
        self.row['metrics']['failed_rpcs'] = 1
        with self.assertRaises(ValueError):
            validate(self.row, self.job, None)


if __name__ == '__main__':
    unittest.main()
