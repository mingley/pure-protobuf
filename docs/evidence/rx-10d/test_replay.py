"""Failure controls for the server sweep. The client sweep has its own tests."""

from copy import deepcopy
import gzip
import json
import unittest

from replay import HERE, verify


class Replay(unittest.TestCase):
    def test_paired_producers(self):
        doc = json.loads(gzip.decompress((HERE / "cells.json.gz").read_bytes()))
        self.assertEqual(len(verify(doc)), 66)
        for reason, edit in (
            ("paced control", lambda rows: rows.pop()),
            ("producer", lambda rows: rows[0]["server_ready"].update(inline_enabled="true")),
            ("wrong server", lambda rows: rows[2]["server_args"].__setitem__(2, "--transport=native")),
            ("wrong client", lambda rows: rows[0]["client_args"].__setitem__(1, "--transport=tonic")),
            ("service latency", lambda rows: rows[0]["metrics"]["service_latency_nanos"].update(p99_nanos=-1)),
            ("timing instrumentation", lambda rows: rows[0].update(server_hooks=["allocation_count.so"])),
            ("CPU checkpoint", lambda rows: rows[16]["marks"].pop()),
            ("wrong allocation endpoint", lambda rows: rows[32].update(server_hooks=["allocation_count.so"])),
        ):
            with self.subTest(reason=reason), self.assertRaises(ValueError):
                changed = deepcopy(doc)
                edit(changed["cells"])
                verify(changed)


if __name__ == "__main__":
    unittest.main()
