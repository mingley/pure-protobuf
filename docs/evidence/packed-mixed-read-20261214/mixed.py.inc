    # All continuation masks after eight short values. Up to seven
    # remaining bytes can be truncated but cannot overflow a varint.
    start = bytes(range(1, 9))
    for n in range(1, 8):
        for mask in range(1 << n):
            tail = bytes(0x81 if mask & (1 << i) else 1 for i in range(n))
            yield packed(start + tail), tail[-1] < 128, True
    for width in range(2, 8):
        tail = varint(1 << (7 * (width - 1)))
        yield packed(start + tail), True, True
        yield packed(start) + packed(tail), True, True
        yield packed(start + tail[:-1]) + packed(tail[-1:]), False, True
