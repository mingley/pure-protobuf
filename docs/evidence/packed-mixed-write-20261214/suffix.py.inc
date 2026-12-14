    # First wider ID after a short prefix. Split fields should forward
    # exactly like one field. A truncated last varint must still fail.
    neg = varint((1 << 64) - 1)
    for count in (7, 8, 9, 12, 14, 15, 16, 17, 31, 32, 33):
        prefix = bytes(range(1, count + 1))
        for tail in (varint(128), varint(1 << 14), varint(1 << 21),
                     varint((1 << 31) - 1), neg, varint((1 << 64) - (1 << 31)),
                     varint(128) + neg, varint((1 << 32) - 1)):
            yield packed(prefix + tail), True, True
            yield packed(prefix) + packed(tail), True, True
            yield packed(prefix + tail[:-1]), False, True
