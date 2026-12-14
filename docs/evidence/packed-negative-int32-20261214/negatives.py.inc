    for n in (1, 2, 7, 8, 9, 10, 15, 16, 17, 31, 32, 33, 128, 513):
        values = [(-1, -(2**31), -128, -16384)[i % 4] for i in range(n)]
        data = b"".join(varint((1 << 64) + v) for v in values)
        yield packed(data), True, True
        # Five-byte varints narrow to the same negative int32 values.
        yield packed(b"".join(varint((1 << 32) + v) for v in values)), True, True
        yield packed(data[:80]) + packed(data[80:]), True, True
        yield packed(data[:-1]), False, True
        for pos in (0, n // 2, n - 1, n):
            offset = 10 * pos
            yield packed(data[:offset] + varint(128) + data[offset:]), True, True
