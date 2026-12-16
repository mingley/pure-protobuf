import unittest

from budget import validate
from polls import Call, tail

# The final request DATA was observed exactly at first poll entry.
STREAM = Call(1, 2, 3, 4, 35, 6, 7, 8, 9, 10, 2, 20, 15, 17, 18, 24, 20)


class PollTests(unittest.TestCase):
    def test_gap_and_request_order(self):
        STREAM.validate()
        self.assertEqual(STREAM.gap, 15)
        self.assertTrue(STREAM.observed)
        self.assertFalse(STREAM._replace(data=11).observed)
        STREAM._replace(polls=1, active=35).validate()

    def test_concurrent_producer_and_clock_resolution(self):
        # Start inside spawn, after spawn, or after headers have been queued.
        for start in (18, 19, 25, 40, 56):
            with self.subTest(start=start):
                STREAM._replace(producer=start, cpu=21).validate()

    def test_select_and_handler_may_run_in_different_polls(self):
        validate([[1, 2, 1, 0, 2], [0, 2, 2, 1, 2]], 2)
        for row in ([1, 2, 0, 0, 2], [1, 1, 1, 0, 2], [0, 2, 2, 3, 1]):
            with self.assertRaises(ValueError):
                validate([row], 1)
        with self.assertRaises(ValueError):
            validate([], 1)

    def test_invalid_markers(self):
        for change in (dict(polls=0), dict(polls=1), dict(active=0), dict(active=36),
                       dict(first=-1), dict(cpu=True), dict(returned=17),
                       dict(returned=37), dict(handler=19), dict(active=5),
                       dict(producer=17), dict(producer=57)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                STREAM._replace(**change).validate()

    def test_slow_streams_selected_once_by_whole_interval(self):
        worst = STREAM._replace(respond=50, active=20)
        most_active = STREAM._replace(respond=45, active=44)
        sample = [STREAM] * 98 + [worst, most_active]
        self.assertEqual(tail(sample), [worst])
        self.assertEqual(tail(sample + [STREAM]), [most_active, worst])


if __name__ == "__main__":
    unittest.main()
