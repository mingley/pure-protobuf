import unittest

from stages import validate


class Stages(unittest.TestCase):
    def test_end_of_request_can_follow_first_poll(self):
        validate([[1, 2, 3, 4, 5, 6, 7, 8, 0, 2], [1, 2, 3, 4, 5, 6, 7, 8, 11, 13]], 2)

    def test_missing_and_backwards_events(self):
        for row in ([0] * 9, [-1] + [1] * 9, [1] * 8 + [3, 2], [1] * 8 + [3, 6]):
            with self.subTest(row=row), self.assertRaises(ValueError):
                validate([row], 1)
        with self.assertRaises(ValueError):
            validate([], 1)


if __name__ == '__main__':
    unittest.main()
