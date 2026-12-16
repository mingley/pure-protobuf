"""Synthetic crossing, short write, and bad-join checks. No sockets or builds."""
from io import BytesIO
import struct
import unittest

from pair import CLIENT, join, read, wire


def trace(native):
    # HEADERS and only the first DATA envelope fit in write one. The first
    # message crosses frames. Write three returns after the reader's decode.
    frames = [(1, 7, 1, 4), (1, 900, 0, 0), (1, 2010, 0, 0),
              (1, 1230, 0, 0), (1, 6, 1, 5)]
    output = bytearray()
    offset = index = 0
    for start, end, n, count in [(70, 72, 25, 1), (74, 76, 1000, 1),
                                 (80, 84, 1919, 1), (90, 92, 1254, 2)]:
        output.extend(wire.CALL.pack(start, end, offset, 2048, n, 1, 0, 2, count))
        for frame in frames[index:index + count]:
            output.extend(wire.FRAME.pack(*frame))
        offset += n
        index += count
    head = wire.HEADER.pack(len(output) + wire.HEADER.size, offset, 1, 4, 5, 0)
    budget = struct.pack("<4Q", 0, 0, 0, int(native))
    stage = [12, 13, 18, 19, 20, 40, 43, 1, 20, 17, 28, 30, 31, 36] + [0] * 21
    if native:
        stage[14:18] = [26, 0, 11, 17]
        budget += wire.POLL.pack(128, 123, 0, 4, 1, 0, 0, 0, 4, 0, 0, 1, 0, 0, 8, 98, 1)
        budget += struct.pack("<4Q", 69, 73, 79, 89)
    client = CLIENT.pack(1, 10, 82, 96)
    return read(BytesIO(head + output), budget, wire.MARKS.pack(*stage), client, 1)


class TestPair(unittest.TestCase):
    def test_split_headers_and_partial_data(self):
        for peer in ("native", "tonic"):
            row, = join(trace(peer == "native"), peer, 1)
            self.assertEqual((row["header_end"], row["data_start"], row["frame_start"],
                              row["decoded"], row["frame_end"]), (72, 74, 80, 82, 84))
            self.assertIs(row["deferred"], False if peer == "native" else None)

    def test_reject_bad_join(self):
        for bad in (dict(accepts=2), dict(clients=[]), dict(clients=[[3, 10, 82, 96]]),
                    dict(clients=[[1, 10, 75, 96]]), dict(clients=[[1, 42, 82, 96]]),
                    dict(streams=[]), dict(bytes=123)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                join({**trace(True), **bad}, "native", 1)

    def test_reject_missing_last_frame_and_wrong_stream(self):
        for value in [(1, 6, 0, 0), (3, 6, 1, 5)]:
            raw = trace(False)
            raw["frames"][-1] = value
            with self.assertRaises(ValueError):
                join(raw, "tonic", 1)


if __name__ == "__main__":
    unittest.main()
