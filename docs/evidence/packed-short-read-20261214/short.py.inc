    # One-byte runs and two-byte values straddling a window boundary.
    for n in range(7, 18):
        data = bytes([127]) * n
        yield packed(data), True, True
        yield packed(bytes(range(n))), True, True
        yield packed(data[:-2] + varint(128)), True, True
        yield packed(data[:-2] + b"\x81\x00"), True, True
        mid = n // 2
        yield packed(data[:mid] + varint(128) + data[mid + 2:]), True, True
        yield packed(data[:-1] + b"\x80"), False, True
        # A second field may not complete the unfinished value.
        yield packed(data[:-1] + b"\x80") + packed(b"\x01"), False, True
    for a, b in ((8, 9), (9, 9), (15, 0)):
        yield packed(b"\x01" * a) + packed(b"\x7f" * b), True, True
