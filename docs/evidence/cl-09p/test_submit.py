"""Offline controls for CL-09p submission attribution."""
import unittest

from compare import N, WARM, parse
from submit import replay, split


class Submissions(unittest.TestCase):
    def test_saved(self):
        windows = replay()
        self.assertEqual(len(windows), 9)
        self.assertEqual(sum(r * 10 <= 166_236 for r, _, _ in windows.values()), 4)
        totals = [sum(c[i] for _, c, _ in windows.values()) for i in range(4)]
        self.assertEqual(totals, [544, 390, 3, 1399])
        self.assertEqual(windows[2, "repeat"][2], [[0, 153, 8, 4], [5, 440, 3, 2]])
        self.assertEqual(windows[3, "base"][2], [[4, 181, 16, 7], [13, 153, 15, 7]])

    def test_boundaries(self):
        # Last warmup shares the first timer read. The sender was already
        # late when submitting that warmup. Count even rejected attempts.
        data = ("100 40 50 1\n" + "1 2 3\n" * (WARM - 1) +
                "300000 250011 250012\n50000 12 13\n80011 13 14\n"
                "80010 11 12\n80000 11 -1\n80000 10 11\n" + "1 2 3\n" * (N - 5))
        parse(data, "queue")
        _, counts, slots = split(data, 109)  # 10.9 ns budget
        self.assertEqual(counts, (1, 1, 1, 1))
        self.assertEqual(slots, [[0, 0, 0, 1], [0, 0, 0, 0]])
        with self.assertRaisesRegex(ValueError, "before previous submit"):
            split(data.replace("50000 12", "50001 12"), 109)


if __name__ == "__main__":
    unittest.main()
